//! What leaves a gun, how it flies, and what it does when it lands: the
//! bullet, the rocket and the flame, the explosions, the fires a rocket
//! leaves on a wall, and cars blowing up.
//!
//! Ported from AmiGTA1 (MIT): `gta_weapon.c`, whose rules it measured from
//! the original. In short:
//!
//! - **Gun timing and projectile flight run at the original's 23.333 Hz**
//!   ([`crate::clock::weapons()`], `Ratio(7, 15)` against 50 Hz), while a
//!   fist punch (`PUNCH_TICKS = 4`), blasts and ground fires stay on AmiGTA1's
//!   50 Hz-scaled constants.
//! - **Projectiles are objects with a heading and a speed**, in a pool of
//!   40 shared by every kind. A unit of speed is half a world pixel per
//!   23.333 Hz step.
//! - **The bullet** (pistol and machine gun) starts just behind the
//!   shooter, moves 15 units a step and dies after 20 steps (~857 ms). Each
//!   step it is tested first against flat faces (fences, railings, doors),
//!   then people, then cars, then the block under it, where a wall stops
//!   it. No shot stops on water: it flies on over it (the owner's call in
//!   M6b, where AmiGTA1 stops them there).
//! - **The rocket** starts ahead of him, speeds up from 10 units to 15, has
//!   no range limit and bursts on the first thing it meets. Against a wall
//!   it leaves one fire, burning about 22 s.
//! - **The tank's shell** is a rocket from the muzzle of its turret, a little
//!   slower to start (7 units, up to 17). The cannon fires only during a kill
//!   frenzy, about once a second, 99 shells to a frenzy ([`Cannon`]).
//! - **The flame** is a puff a step that lives ten frames. It sets alight
//!   everybody it passes through and stops only at a car or a wall.
//! - **An explosion** kills people inside 17 px, sets them alight out to
//!   30, and writes off any car within 32, whose own fuse then runs: that
//!   is the chain reaction, a car every ten game frames.
//! - **A car blowing up** is one blast, three for anything heavier than a
//!   car, five for the tanker. One the player wrecked pays 100, doubling
//!   along a chain, but nothing if it is 8 blocks or more from him.
//!
//! The player is neither a ped nor a fleet car, so he is a [`Target`] the
//! world sets once a tick; what reached him is counted in [`Hurt`] until
//! the world reads it.

use ppc_fixed::fx::FP;
use ppc_fixed::trig::{cos, sin};
use ppc_formats::style::CarInfo;

use crate::cars;
use crate::hash::StateHasher;
use crate::map::{SimMap, ground};
use crate::peds::{Killer, Peds};
use crate::pickups::Pickups;
use crate::score::{self, Score, crime};
use crate::traffic::{self, Traffic};

/// The weapons, in the order the cycle keys step through them.
pub mod weapon {
    pub const FIST: usize = 0;
    pub const PISTOL: usize = 1;
    pub const MACHINE_GUN: usize = 2;
    pub const ROCKET: usize = 3;
    pub const FLAME: usize = 4;
    pub const COUNT: usize = 5;
}

/// What a crate of each weapon holds: the original's numbers. (AmiGTA1
/// triples them because it has no crates; ours come with the pickups.)
/// The gun a ped fires for `PED_WEAPON`'s number, which is the crates':
/// 1 pistol, 2 machine gun, 3 rocket, 4 flamethrower; 0 (none given) is
/// the gunmen's and the police's pistol (`ped_weapon.probe`,
/// docs/M6B_PROBES.md, PED_WEAPON).
pub fn ped_gun(n: u8) -> usize {
    match n {
        2 => weapon::MACHINE_GUN,
        3 => weapon::ROCKET,
        4 => weapon::FLAME,
        _ => weapon::PISTOL,
    }
}

pub const CRATE_AMMO: [i32; weapon::COUNT] = [0, 20, 20, 5, 10];
/// The machine gun and the flamethrower fire five shots on one unit.
pub const AMMO_PER_UNIT: i32 = 5;

/// Ticks between shots.
pub fn cooldown(w: usize) -> i32 {
    match w {
        weapon::PISTOL => 10,
        weapon::MACHINE_GUN | weapon::FLAME => 1,
        weapon::ROCKET => 20,
        _ => 0,
    }
}

/// A punch: six states of four ticks; the blow lands as the third ends.
pub const PUNCH_TICKS: i32 = 4;
pub const PUNCH_STATES: i32 = 6;
const PUNCH_LANDS_AT: i32 = PUNCH_TICKS * (PUNCH_STATES - 2);

/// The player's weapons: which he holds, his ammunition, and the fire key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Arms {
    pub weapon: usize,
    /// Units of ammunition per weapon; the fist needs none.
    pub ammo: [i32; weapon::COUNT],
    /// Shots left on the current unit, for the guns that fire five a unit.
    sub: [i32; weapon::COUNT],
    /// Ticks until the gun fires again.
    cool: i32,
    /// Ticks left of a punch in the air.
    pub punch_left: i32,
    /// The fire key, held.
    pub fire_held: bool,
    /// Fire pressed or held between 23.333 Hz weapon steps, consumed on the next step.
    fire_queued: bool,
    /// Endless weapon from a kill frenzy (`0` when none).
    pub inf_w: usize,
    /// Ticks left of the endless weapon.
    pub inf_ticks: i32,
    inf_save_w: usize,
    inf_save_ammo: [i32; weapon::COUNT],
}

impl Default for Arms {
    fn default() -> Self {
        Arms {
            weapon: weapon::FIST,
            ammo: [0; weapon::COUNT],
            sub: [0, 0, AMMO_PER_UNIT, 0, AMMO_PER_UNIT],
            cool: 0,
            punch_left: 0,
            fire_held: false,
            fire_queued: false,
            inf_w: 0,
            inf_ticks: 0,
            inf_save_w: weapon::FIST,
            inf_save_ammo: [0; weapon::COUNT],
        }
    }
}

/// What the fire key did this tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Trigger {
    /// A punch thrown: it lands a few ticks later.
    Swing,
    /// A punch landing now.
    Blow,
    /// A shot of the held weapon.
    Shot(usize),
}

impl Arms {
    /// The next weapon with ammunition (or the fist), forwards or back.
    pub fn cycle(&mut self, forward: bool) {
        let mut w = self.weapon;
        for _ in 0..weapon::COUNT {
            w = if forward {
                (w + 1) % weapon::COUNT
            } else {
                (w + weapon::COUNT - 1) % weapon::COUNT
            };
            if w == weapon::FIST || self.ammo[w] > 0 {
                break;
            }
        }
        self.weapon = w;
    }

    /// Whether [`Self::cycle`] has anything to change to.
    pub fn can_cycle(&self) -> bool {
        (0..weapon::COUNT).any(|w| w != self.weapon && (w == weapon::FIST || self.ammo[w] > 0))
    }

    /// Hand him weapon `w` with `rounds` units (the scripts' order).
    pub fn give(&mut self, w: usize, rounds: i32) {
        if w < weapon::COUNT {
            self.weapon = w;
            self.ammo[w] = rounds;
        }
    }

    /// Every gun gone: wasted or busted.
    pub fn disarm(&mut self) {
        self.ammo = [0; weapon::COUNT];
        self.weapon = weapon::FIST;
        self.fire_held = false;
        self.fire_queued = false;
        self.inf_w = 0;
        self.inf_ticks = 0;
    }

    /// Hand him an endless weapon for `ticks` ticks (e.g. a kill frenzy),
    /// saving his previous weapon and ammunition to restore when it ends.
    pub fn give_endless(&mut self, w: usize, ticks: i32) {
        if !(weapon::PISTOL..weapon::COUNT).contains(&w) {
            return;
        }
        if self.inf_ticks <= 0 {
            self.inf_save_w = self.weapon;
            self.inf_save_ammo = self.ammo;
        }
        self.inf_w = w;
        self.inf_ticks = ticks;
        self.weapon = w;
        self.ammo[w] = 99;
    }

    /// End the endless weapon now (`STOP_FRENZY`), as if its time ran out;
    /// returns the restored weapon, or None when there was none.
    pub fn stop_endless(&mut self) -> Option<usize> {
        if self.inf_ticks <= 0 {
            return None;
        }
        self.inf_ticks = 1;
        self.step_endless()
    }

    /// Step the endless weapon timer; returns the restored weapon when it expires.
    pub fn step_endless(&mut self) -> Option<usize> {
        if self.inf_ticks <= 0 {
            return None;
        }
        self.inf_ticks -= 1;
        if self.inf_ticks > 0 {
            return None;
        }
        let w = self.inf_w;
        self.inf_w = 0;
        self.ammo[w] = self.inf_save_ammo[w];
        if self.weapon == w && self.ammo[w] <= 0 {
            let mut pick = self.inf_save_w;
            if pick >= weapon::COUNT || (pick > weapon::FIST && self.ammo[pick] <= 0) {
                pick = (weapon::PISTOL..weapon::COUNT)
                    .find(|&k| self.ammo[k] > 0)
                    .unwrap_or(weapon::FIST);
            }
            self.weapon = pick;
        }
        Some(self.weapon)
    }

    /// A gun out with the fire key held: drawn armed.
    pub fn armed(&self) -> bool {
        self.fire_held && self.weapon != weapon::FIST
    }

    /// One tick of the fire key. A punch in the air runs every simulation tick
    /// (`50 Hz`); gun cooldowns and triggers step on the `23.333 Hz` weapon
    /// clock (`gun_step`), with `fire_queued` latching presses between steps.
    /// `can` is whether he may start one (on his feet, not in a car or
    /// mid-animation).
    pub fn tick(&mut self, can: bool, gun_step: bool) -> Option<Trigger> {
        if gun_step && self.cool > 0 {
            self.cool -= 1;
        }
        let mut out = None;
        if self.punch_left > 0 {
            self.punch_left -= 1;
            if self.punch_left == PUNCH_LANDS_AT {
                out = Some(Trigger::Blow);
            }
        }
        if self.weapon == weapon::FIST {
            self.fire_queued = false;
            if self.fire_held && can && self.punch_left == 0 {
                self.punch_left = PUNCH_TICKS * PUNCH_STATES;
                return Some(Trigger::Swing);
            }
            return out;
        }
        if self.fire_held && can {
            self.fire_queued = true;
        }
        if !gun_step {
            return out;
        }
        let want_fire = can && (self.fire_held || self.fire_queued);
        self.fire_queued = false;
        if want_fire && self.cool == 0 && self.ammo[self.weapon] > 0 {
            return Some(Trigger::Shot(self.weapon));
        }
        out
    }

    /// The shot left the gun: the cooldown starts and the ammunition is
    /// spent. Returns true when it ran out, and he is back to the pistol
    /// if he has rounds for it, else his fists.
    pub fn spent(&mut self) -> bool {
        let w = self.weapon;
        self.cool = cooldown(w);
        if self.inf_w != 0 && self.inf_w == w && self.inf_ticks > 0 {
            self.ammo[w] = 99;
            return false;
        }
        if self.sub[w] > 0 {
            self.sub[w] -= 1;
            if self.sub[w] == 0 {
                self.sub[w] = AMMO_PER_UNIT;
                self.ammo[w] -= 1;
            }
        } else {
            self.ammo[w] -= 1;
        }
        if self.ammo[w] > 0 {
            return false;
        }
        self.ammo[w] = 0;
        self.weapon = if self.ammo[weapon::PISTOL] > 0 {
            weapon::PISTOL
        } else {
            weapon::FIST
        };
        true
    }

    pub fn sim_hash(&self, h: &mut StateHasher) {
        h.u32(self.weapon as u32);
        for v in self.ammo.iter().chain(&self.sub) {
            h.i32(*v);
        }
        h.i32(self.cool);
        h.i32(self.punch_left);
        h.bool(self.fire_held);
        h.bool(self.fire_queued);
        if self.inf_ticks > 0 {
            h.u32(self.inf_w as u32);
            h.i32(self.inf_ticks);
        }
    }
}

/// Shells a kill frenzy gives the tank's cannon.
pub const SHELLS: i32 = 99;
/// Game frames (23.333 Hz) between shells while fire is held: about one a
/// second (`GTA8.EXE`'s counter went 97, 96, 95 … at 1.03 to 1.2 s).
pub const SHELL_COOL: i32 = 24;

/// The tank's cannon. It fires only in a tank during a kill frenzy (in
/// `GTA8.EXE` no key fires it otherwise); the frenzy loads it with
/// [`SHELLS`], and each shell leaves along the turret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Cannon {
    pub shells: i32,
    /// Game frames until it fires again.
    cool: i32,
    /// Fire pressed between game frames, for the next.
    queued: bool,
}

impl Cannon {
    /// A frenzy started: a full load.
    pub fn load(&mut self) {
        self.shells = SHELLS;
    }

    /// One tick of the fire key (`held`, from a press as [`Arms`] reads
    /// it), with the cannon able to fire (`can`: in a tank, in a frenzy).
    /// True when a shell leaves now, on a game frame (`gun_step`).
    pub fn tick(&mut self, can: bool, held: bool, gun_step: bool) -> bool {
        if gun_step && self.cool > 0 {
            self.cool -= 1;
        }
        if !can {
            self.queued = false;
            return false;
        }
        if held {
            self.queued = true;
        }
        if !gun_step {
            return false;
        }
        let fire = (held || self.queued) && self.cool == 0 && self.shells > 0;
        self.queued = false;
        if fire {
            self.shells -= 1;
            self.cool = SHELL_COOL;
        }
        fire
    }

    pub fn sim_hash(&self, h: &mut StateHasher) {
        h.i32(self.shells);
        h.i32(self.cool);
        h.bool(self.queued);
    }
}

/// The original's single pool, for every kind of projectile.
pub const MAX_SHOTS: usize = 40;
pub const MAX_BLASTS: usize = 4;
pub const MAX_SPLATS: usize = 16;
pub const MAX_FIRES: usize = 8;

const BULLET_SPEED: i32 = 15;
const BULLET_LIFE: i32 = 20;
const ROCKET_SPEED: i32 = 10;
const ROCKET_SPEED_MAX: i32 = 15;
/// The tank's shell: 7 units on its first step, 3 more each step after, up
/// to 17. Measured in M6b under DOSBox-X, the same on two shells: 3.3, 5.0,
/// 6.5, 8.0, 8.4 world px a game frame (`vc_tank_shell.probe`).
const SHELL_SPEED: i32 = 7;
const SHELL_SPEED_MAX: i32 = 17;
/// The shell leaves the turret's muzzle, this many px from its centre: the
/// barrel's tip on screen (`tank_turret_rate`, the barrel pointing east:
/// 92 screen px at 110 a block, 54 of the style's pixels). Screen distances
/// up and down read 1.2 times short: `GTA8.EXE` draws a block about 110
/// screen px wide but 91 high.
pub const MUZZLE_PX: i64 = 26;
/// The turret as the style draws it: a dome (object `0x21`) over a barrel
/// (object `0x22`), whose centre sits this many px ahead of the dome's. The
/// barrel's art is 26 px long and points north, the dome's south; with its
/// base on the pivot, the barrel's tip is at [`MUZZLE_PX`].
pub const OBJ_TURRET: usize = 0x21;
pub const OBJ_BARREL: usize = 0x22;
pub const BARREL_PX: i64 = 13;
const FLAME_SPEED_MAX: i32 = 7;
/// A puff lives this many frames.
pub const FLAME_FRAMES: i32 = 10;
/// The rocket's sprite cycles this many frames.
pub const ROCKET_FRAMES: i32 = 3;

/// An explosion's frames, and our ticks to a frame.
pub const BLAST_FRAMES: i32 = 12;
const BLAST_TICKS: i32 = 4;
/// An explosion's reach, world px: it kills inside the first, sets alight
/// out to the second, and writes off cars within the third. The third is
/// measured in M6b under DOSBox-X: a wreck's blast wrote off a car 1 block
/// away but not one 1.5 or 2 blocks away (`tank_blast_reach`).
const BLAST_KILL_PX: i64 = 17;
const BLAST_BURN_PX: i64 = 30;
const BLAST_CAR_PX: i64 = 32;

/// Where a bullet stopped: a brief splat. Measured in M6b under DOSBox-X
/// (`weapons_open.probe` / `weapons_rate.probe`): five game frames at 23.333 Hz
/// (~214 ms).
const SPLAT_TICKS: i32 = 5;

/// A fire left on the ground by the script's explosion burns this long
/// (AmiGTA1's; not yet measured in `GTA8.EXE`).
const FIRE_TICKS: i32 = 250;
/// The one fire a rocket (or a tank shell) leaves when it bursts on a wall
/// burns about 22 s: measured by hand in M6b under DOSBox-X, the same for
/// both (`docs/M6B_TANK_TEST_PLAN.md`, B3 and B5). AmiGTA1 lights three
/// for 250 ticks.
const WALL_FIRE_TICKS: i32 = 1100;
/// It sets alight anybody within this many px.
const FIRE_REACH_PX: i64 = 8;
/// A car the player wrecked pays only when it blows up nearer him than this
/// along both axes: 8 blocks. Measured in M6b under DOSBox-X straight up a
/// road from a standing tank (`tank_range`, `tank_chain`): a wreck 7 blocks
/// off paid, one 8 off did not. Taken as a square, the same across the screen
/// and for a rocket's wreck (the owner's call, 2026-11-27).
const PAY_REACH_PX: i64 = 8 * 32;
/// A car standing in it takes 5 points every this many ticks.
const FIRE_CAR_EVERY: i32 = 4;
/// Its sprite's frames, and our ticks to a frame.
pub const FIRE_FRAMES: i32 = 8;
const FIRE_FRAME_TICKS: i32 = 6;

/// What a projectile is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    #[default]
    Bullet,
    Rocket,
    Flame,
    /// The tank's: a rocket in all it does, but for its speed.
    Shell,
}

impl Kind {
    /// The rocket and the shell burst on whatever they meet.
    pub fn bursts(self) -> bool {
        matches!(self, Kind::Rocket | Kind::Shell)
    }

    fn name(self) -> &'static str {
        match self {
            Kind::Bullet => "bullet",
            Kind::Rocket => "rocket",
            Kind::Flame => "flame",
            Kind::Shell => "shell",
        }
    }
}

/// A projectile in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Shot {
    pub x: i64,
    pub y: i64,
    pub layer: i32,
    /// The direction of travel, 0..=255.
    pub heading: i32,
    pub kind: Kind,
    /// Units (half px) a tick.
    pub speed: i32,
    /// 1-based frame of its sprite run.
    pub frame: i32,
    /// Ticks left; 0 is no limit.
    life: i32,
    /// The ped who fired it; `None` for the player.
    pub owner: Option<usize>,
    /// Ticks before it may hit anybody, so a man firing on the run does not
    /// run into his own shot.
    grace: i32,
    pub alive: bool,
}

/// Where a bullet stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Splat {
    pub x: i64,
    pub y: i64,
    pub layer: i32,
    pub ticks: i32,
}

/// An explosion, drawn as four quarter sprites; `frame` 0 is free.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Blast {
    pub x: i64,
    pub y: i64,
    pub layer: i32,
    pub frame: i32,
    tick: i32,
}

/// A fire burning on the ground; `ticks` 0 is out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Fire {
    pub x: i64,
    pub y: i64,
    pub layer: i32,
    pub ticks: i32,
    pub frame: i32,
    frame_tick: i32,
}

/// How near the player's centre, each way in world px, somebody else's
/// bullet must pass to hit him on foot: his mark, far smaller than his
/// six-pixel body against blasts and flames. In GTA8.EXE gunmen's bullets
/// that passed about 3 px from his centre missed him, and those nearer
/// than a pixel killed him (docs/M6B_PROBES.md, gang roles); the owner's
/// call (2026-12-12), where ppc-sim had 7.
const PLAYER_BULLET_PX: i64 = 2;

/// The player as the weapons see him: on foot a six-pixel body, in a car
/// its box squared off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Target {
    pub x: i64,
    pub y: i64,
    pub layer: i32,
    /// Half length and width of his car, when he is in one.
    pub car: Option<(i32, i32)>,
}

/// What reached the player since the world last looked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Hurt {
    /// Bullets that hit him on foot.
    pub bullets: i32,
    /// Bullets that hit his car.
    pub car_hits: i32,
    /// Blasts he was inside the killing ring of.
    pub blast: i32,
    /// Ticks of fire.
    pub burn: i32,
}

/// Counts for the log and the tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Stats {
    pub fired: u64,
    pub ped: u64,
    pub car: u64,
    pub wall: u64,
    pub expired: u64,
    pub blasts: u64,
    pub fires: u64,
}

/// The world the projectiles fly through, for one call.
pub struct Street<'a> {
    pub map: &'a SimMap,
    pub cars: &'a [CarInfo],
    pub peds: &'a mut Peds,
    pub traffic: &'a mut Traffic,
    pub pickups: &'a mut Pickups,
    pub score: &'a mut Score,
    pub say: &'a mut dyn FnMut(String),
}

impl Street<'_> {
    fn crime(&mut self, c: usize) {
        if let Some(l) = self.score.crime(c) {
            (self.say)(l);
        }
    }

    fn force_level(&mut self, level: i32) {
        if let Some(l) = self.score.force_level(level) {
            (self.say)(l);
        }
    }

    /// The fleet car whose body `(x, y)` is in, with a pixel of margin.
    fn car_at(&self, x: i64, y: i64, layer: i32) -> Option<usize> {
        self.traffic.car_at(self.cars, x, y, layer, 1)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Weapons {
    pub shots: Vec<Shot>,
    #[serde(with = "serde_big_array::BigArray")]
    pub splats: [Splat; MAX_SPLATS],
    splat_next: usize,
    #[serde(with = "serde_big_array::BigArray")]
    pub blasts: [Blast; MAX_BLASTS],
    #[serde(with = "serde_big_array::BigArray")]
    pub fires: [Fire; MAX_FIRES],
    /// Where the player was when the world last said.
    pub target: Option<Target>,
    pub hurt: Hurt,
    pub stats: Stats,
}

impl Default for Weapons {
    fn default() -> Self {
        Weapons {
            shots: vec![Shot::default(); MAX_SHOTS],
            splats: [Splat::default(); MAX_SPLATS],
            splat_next: 0,
            blasts: [Blast::default(); MAX_BLASTS],
            fires: [Fire::default(); MAX_FIRES],
            target: None,
            hurt: Hurt::default(),
            stats: Stats::default(),
        }
    }
}

/// Q14 forward and right unit vectors for an angle.
/// Who a shot's owner is, as the dead ped's killer: the player, or the
/// ped in slot `owner` by his serial.
fn shooter(peds: &Peds, owner: Option<usize>) -> Killer {
    match owner {
        None => Killer::Player,
        Some(slot) => Killer::Ped(peds.p.get(slot).map_or(0, |p| p.serial)),
    }
}

fn axes(a: i32) -> (i64, i64, i64, i64) {
    (
        i64::from(sin(a)),
        -i64::from(cos(a)),
        i64::from(cos(a)),
        i64::from(sin(a)),
    )
}

/// What one bullet costs a vehicle: 5 points, or 2 for the heavy bodies
/// (buses and both halves of an articulated lorry). At 75 or more the next
/// hit finishes it.
pub fn bullet_damage(ci: &CarInfo, damage: i32) -> i32 {
    if damage >= 75 {
        return cars::WRECKED - damage;
    }
    if ci.vtype <= CLASS_JUGG_BACK { 2 } else { 5 }
}

/// Vehicle classes, as the style stores them.
const CLASS_JUGG_BACK: u8 = 2;
const CLASS_TRAIN: u8 = 8;
const CLASS_TRAM: u8 = 9;
const CLASS_BOAT: u8 = 13;
const CLASS_TANK: u8 = 14;

impl Weapons {
    /// Projectiles in flight.
    pub fn alive(&self) -> usize {
        self.shots.iter().filter(|s| s.alive).count()
    }

    /// The player's position for the next tick's hits.
    pub fn set_target(&mut self, t: Target) {
        self.target = Some(t);
    }

    /// What reached the player since the last call, cleared.
    pub fn take_hurt(&mut self) -> Hurt {
        std::mem::take(&mut self.hurt)
    }

    /// Is the player within `r` px of `(x, y)` on `layer`?
    fn target_within(&self, x: i64, y: i64, layer: i32, r: i64) -> bool {
        let Some(t) = self.target else {
            return false;
        };
        if t.layer != layer {
            return false;
        }
        let body = t.car.map_or(6, |(hl, hw)| i64::from(hl.max(hw)));
        let reach = body + r;
        ((t.x - x) >> FP).abs() <= reach && ((t.y - y) >> FP).abs() <= reach
    }

    /// Did a shot's step from `(x0, y0)` to `(x1, y1)` pass through the
    /// player on foot? Points no more than a pixel apart along the step,
    /// each against his mark ([`PLAYER_BULLET_PX`]).
    fn target_on_path(&self, x0: i64, y0: i64, x1: i64, y1: i64, layer: i32) -> bool {
        let Some(t) = self.target else {
            return false;
        };
        if t.layer != layer {
            return false;
        }
        let (ddx, ddy) = (x1 - x0, y1 - y0);
        let n = (ddx.abs().max(ddy.abs()) >> FP) + 1;
        (1..=n).any(|k| {
            let (x, y) = (x0 + ddx / n * k, y0 + ddy / n * k);
            ((t.x - x) >> FP).abs() <= PLAYER_BULLET_PX
                && ((t.y - y) >> FP).abs() <= PLAYER_BULLET_PX
        })
    }

    fn splat(&mut self, x: i64, y: i64, layer: i32) {
        self.splats[self.splat_next] = Splat {
            x,
            y,
            layer,
            ticks: SPLAT_TICKS,
        };
        self.splat_next = (self.splat_next + 1) % MAX_SPLATS;
    }

    /// A fire on the ground, burning `ticks`: the first slot out, or else
    /// the one with the least left to burn.
    fn light(&mut self, x: i64, y: i64, layer: i32, ticks: i32) {
        let mut pick = 0;
        for (i, f) in self.fires.iter().enumerate() {
            if f.ticks == 0 {
                pick = i;
                break;
            }
            if f.ticks < self.fires[pick].ticks {
                pick = i;
            }
        }
        self.fires[pick] = Fire {
            x,
            y,
            layer,
            ticks,
            frame: 0,
            frame_tick: 0,
        };
        self.stats.fires += 1;
    }

    /// One shot of weapon `w` from a shooter at `(x, y)` facing `angle`;
    /// `running` picks the muzzle and, for the flame, his speed. `owner` is
    /// the ped who fired, `None` for the player. False when nothing left
    /// the gun (the fist, or the pool is full).
    #[allow(clippy::too_many_arguments)]
    pub fn fire(
        &mut self,
        w: usize,
        x: i64,
        y: i64,
        layer: i32,
        angle: i32,
        running: bool,
        owner: Option<usize>,
    ) -> bool {
        if !(weapon::PISTOL..weapon::COUNT).contains(&w) {
            return false;
        }
        let Some(slot) = self.shots.iter().position(|s| !s.alive) else {
            return false;
        };
        let (fx, fy, rx, ry) = axes(angle);
        // Offsets in Q14 multiples: 4 is a pixel, 2 a unit.
        let (kind, speed, life, along, aside, grace) = match (w, running) {
            (weapon::PISTOL | weapon::MACHINE_GUN, false) => {
                (Kind::Bullet, BULLET_SPEED, BULLET_LIFE, -4, 0, 0)
            }
            (weapon::PISTOL | weapon::MACHINE_GUN, true) => {
                (Kind::Bullet, BULLET_SPEED, BULLET_LIFE, -6, 8, 2)
            }
            (weapon::ROCKET, false) => (Kind::Rocket, ROCKET_SPEED, 0, 24, 4, 0),
            (weapon::ROCKET, true) => (Kind::Rocket, ROCKET_SPEED, 0, 4, 12, 1),
            // The flame starts at the shooter's own speed plus four.
            (_, false) => (Kind::Flame, 5, 0, 24, 0, 0),
            (_, true) => (Kind::Flame, 8, 0, 36, 12, 0),
        };
        self.shots[slot] = Shot {
            x: x + fx * along + rx * aside,
            y: y + fy * along + ry * aside,
            layer,
            heading: angle & 255,
            kind,
            speed,
            frame: 1,
            life,
            owner,
            grace,
            alive: true,
        };
        self.stats.fired += 1;
        true
    }

    /// A shell from the player's tank: from the muzzle of a turret centred
    /// on `(x, y)` and pointing `angle`. False when the pool is full.
    pub fn fire_shell(&mut self, x: i64, y: i64, layer: i32, angle: i32) -> bool {
        let Some(slot) = self.shots.iter().position(|s| !s.alive) else {
            return false;
        };
        let (fx, fy, _, _) = axes(angle);
        // A Q14 unit times 4 is a pixel.
        self.shots[slot] = Shot {
            x: x + fx * MUZZLE_PX * 4,
            y: y + fy * MUZZLE_PX * 4,
            layer,
            heading: angle & 255,
            kind: Kind::Shell,
            speed: SHELL_SPEED,
            frame: 1,
            life: 0,
            owner: None,
            grace: 0,
            alive: true,
        };
        self.stats.fired += 1;
        true
    }

    /// A blast at `(x, y)`: a rocket's, a car's or the script's. People
    /// close in die, further out they burn; the player likewise; cars in
    /// reach are written off and blow up [`cars::BLAST_FUSE`] game frames
    /// later. `by_player` scores it.
    pub fn explode(&mut self, st: &mut Street, x: i64, y: i64, layer: i32, by_player: bool) {
        if let Some(b) = self.blasts.iter_mut().find(|b| b.frame == 0) {
            *b = Blast {
                x,
                y,
                layer,
                frame: 1,
                tick: 0,
            };
        }
        self.stats.blasts += 1;
        st.pickups
            .open_at(x, y, layer, BLAST_KILL_PX as i32, &mut *st.say);
        for i in 0..st.peds.p.len() {
            let p = &st.peds.p[i];
            if !p.alive || p.corpse || p.layer != layer {
                continue;
            }
            let (dx, dy) = (((p.x - x) >> FP).abs(), ((p.y - y) >> FP).abs());
            if dx > BLAST_BURN_PX || dy > BLAST_BURN_PX {
                continue;
            }
            if dx <= BLAST_KILL_PX && dy <= BLAST_KILL_PX {
                let kind = st.peds.kill_kind(i);
                st.peds.kill(i, by_player.then_some(Killer::Player));
                if by_player {
                    st.score.event(kind, score::reason::BLOWN);
                    st.crime(crime::MURDER);
                }
            } else {
                // Set alight: the player's blast is paid when he has burnt
                // to death, as burnt (`GTA8.EXE`, the owner's play, M6b).
                st.peds
                    .burn(i, x, y, by_player, by_player.then_some(Killer::Player));
            }
        }
        if self.target_within(x, y, layer, BLAST_KILL_PX) {
            self.hurt.blast += 1;
        } else if self.target_within(x, y, layer, BLAST_BURN_PX) {
            self.hurt.burn += 20;
        }
        for (i, c) in st.traffic.cars[..st.traffic.n].iter_mut().enumerate() {
            if c.done || c.layer != layer || c.damage >= cars::WRECKED {
                continue;
            }
            if ((c.x - x) >> FP).abs() <= BLAST_CAR_PX && ((c.y - y) >> FP).abs() <= BLAST_CAR_PX {
                c.damage = cars::WRECKED;
                c.dmg_bits |= cars::DAMAGE_MASK;
                c.player_kill |= by_player;
                c.fuse = cars::BLAST_FUSE;
                (st.say)(format!(
                    "traffic: car {i} (model {}) is a write-off - burning",
                    c.model
                ));
            }
        }
    }

    /// The script's explosion on one face of block `(bx, by)` (0 west,
    /// 1 east, 2 north, 3 south): the blast just outside that side, and two
    /// fires along the wall either side of it. Returns where it went off.
    #[allow(clippy::too_many_arguments)]
    pub fn explode_face(
        &mut self,
        st: &mut Street,
        bx: i32,
        by: i32,
        layer: i32,
        face: i32,
        by_player: bool,
    ) -> (i64, i64) {
        let cx = (i64::from(bx) * 32 + 16) << FP;
        let cy = (i64::from(by) * 32 + 16) << FP;
        let (out, side) = (20i64 << FP, 10i64 << FP);
        let (ox, oy, sx, sy) = match face & 3 {
            0 => (-out, 0, 0, side),
            1 => (out, 0, 0, side),
            2 => (0, -out, side, 0),
            _ => (0, out, side, 0),
        };
        let (x, y) = (cx + ox, cy + oy);
        self.explode(st, x, y, layer, by_player);
        self.light(x + sx, y + sy, layer, FIRE_TICKS);
        self.light(x - sx, y - sy, layer, FIRE_TICKS);
        (x, y)
    }

    /// A vehicle coming apart: one blast at its centre, or for anything
    /// heavier than a car (and trains, trams, boats and the tank) three,
    /// at the centre and both ends; the tanker (a bus-class body 110 px or
    /// longer) five, adding a pair a quarter of its length either side.
    #[allow(clippy::too_many_arguments)]
    pub fn wreck_car(
        &mut self,
        st: &mut Street,
        ci: &CarInfo,
        cx: i64,
        cy: i64,
        face: i32,
        layer: i32,
        by_player: bool,
    ) {
        let (fx, fy, _, _) = axes(face);
        let hl = i64::from(traffic::world_len(ci) / 2);
        let heavy = ci.vtype <= CLASS_JUGG_BACK
            || matches!(ci.vtype, CLASS_TRAIN | CLASS_TRAM | CLASS_BOAT | CLASS_TANK);
        let n = match (heavy, ci.vtype <= CLASS_JUGG_BACK && hl * 2 >= 110) {
            (false, _) => 1,
            (true, true) => 5,
            (true, false) => 3,
        };
        self.explode(st, cx, cy, layer, by_player);
        for q in 1..n {
            let mut a = if q & 1 != 0 { hl } else { -hl };
            if q >= 3 {
                a /= 2;
            }
            self.explode(st, cx + fx * (a * 4), cy + fy * (a * 4), layer, by_player);
        }
    }

    /// A car bomb going off (`GTA8.EXE` `0x7cad4`, shared by bomb types 2, 4
    /// and 6, whatever the model): four blasts at the body's corners, then
    /// one at its centre, and no wreck blasts after them.
    #[allow(clippy::too_many_arguments)]
    pub fn bomb_blasts(
        &mut self,
        st: &mut Street,
        ci: &CarInfo,
        cx: i64,
        cy: i64,
        face: i32,
        layer: i32,
        by_player: bool,
    ) {
        let (fx, fy, rx, ry) = axes(face);
        let hl = i64::from(traffic::world_len(ci) / 2);
        let hw = i64::from(ci.width >> 1) / 2;
        for (a, l) in [(hl, hw), (hl, -hw), (-hl, hw), (-hl, -hw)] {
            self.explode(
                st,
                cx + (fx * a + rx * l) * 4,
                cy + (fy * a + ry * l) * 4,
                layer,
                by_player,
            );
        }
        self.explode(st, cx, cy, layer, by_player);
    }

    /// One tick: fires burn and blasts advance at `50 Hz`, while splats fade
    /// and projectiles advance on the `23.333 Hz` weapon clock (`gun_step`).
    pub fn tick(&mut self, st: &mut Street, gun_step: bool) {
        if gun_step {
            for s in &mut self.splats {
                if s.ticks > 0 {
                    s.ticks -= 1;
                }
            }
        }
        self.burn_fires(st);
        for b in &mut self.blasts {
            if b.frame > 0 {
                b.tick += 1;
                if b.tick >= BLAST_TICKS {
                    b.tick = 0;
                    b.frame += 1;
                    if b.frame > BLAST_FRAMES {
                        b.frame = 0;
                    }
                }
            }
        }
        self.wreck_sweep(st, gun_step);
        if gun_step {
            for i in 0..MAX_SHOTS {
                if self.shots[i].alive {
                    self.fly(st, i);
                }
            }
        }
    }

    fn burn_fires(&mut self, st: &mut Street) {
        for k in 0..MAX_FIRES {
            let f = &mut self.fires[k];
            if f.ticks == 0 {
                continue;
            }
            f.ticks -= 1;
            f.frame_tick += 1;
            if f.frame_tick >= FIRE_FRAME_TICKS {
                f.frame_tick = 0;
                f.frame = (f.frame + 1) % FIRE_FRAMES;
            }
            let f = *f;
            for i in 0..st.peds.p.len() {
                let p = &st.peds.p[i];
                if !p.alive || p.corpse || p.burn > 0 || p.layer != f.layer {
                    continue;
                }
                if ((p.x - f.x) >> FP).abs() <= FIRE_REACH_PX
                    && ((p.y - f.y) >> FP).abs() <= FIRE_REACH_PX
                {
                    st.peds.burn(i, f.x, f.y, false, None);
                }
            }
            if self.target_within(f.x, f.y, f.layer, FIRE_REACH_PX) {
                self.hurt.burn += 1;
            }
            if f.ticks % FIRE_CAR_EVERY == 0
                && let Some(ci) = st.car_at(f.x, f.y, f.layer)
            {
                let c = &mut st.traffic.cars[ci];
                if !c.wrecked && !c.invuln {
                    c.damage += 5;
                }
            }
        }
    }

    /// Write-offs in the fleet burn their fuse and blow up. First every
    /// fuse counts down, then the cars whose fuse ran out blow up, so the
    /// cars their blasts write off start counting on the next frame,
    /// whatever their place in the fleet: ten frames a step along a chain.
    fn wreck_sweep(&mut self, st: &mut Street, frame: bool) {
        let mut due = Vec::new();
        for i in 0..st.traffic.n {
            if let Some(w) = st.traffic.wreck_step(i, frame, &mut *st.say) {
                due.push(w);
            }
        }
        for w in due {
            let cars = st.cars;
            // The blasts inherit the car's owner (`car+0x132`), so a chain
            // the player started stays his.
            if w.bombed {
                self.bomb_blasts(st, &cars[w.model], w.x, w.y, w.face, w.layer, w.player);
            } else {
                self.wreck_car(st, &cars[w.model], w.x, w.y, w.face, w.layer, w.player);
            }
            // `GTA8.EXE` pays for a car blowing up only when the player
            // caused it (the attacker test at `0x547cf`), and only near him.
            if w.player && self.near_player(w.x, w.y) {
                let paid = st.score.wreck();
                (st.say)(format!("score: wreck +{paid}"));
            }
        }
    }

    /// Is `(x, y)` close enough to the player for a wreck there to pay?
    fn near_player(&self, x: i64, y: i64) -> bool {
        self.target.is_none_or(|t| {
            ((t.x - x) >> FP).abs() < PAY_REACH_PX && ((t.y - y) >> FP).abs() < PAY_REACH_PX
        })
    }

    /// Projectile `i`'s tick.
    fn fly(&mut self, st: &mut Street, i: usize) {
        let s = &mut self.shots[i];
        let (ox, oy) = (s.x, s.y);
        // A unit is half a pixel: Q14 times 2.
        s.x += i64::from(sin(s.heading)) * i64::from(s.speed * 2);
        s.y -= i64::from(cos(s.heading)) * i64::from(s.speed * 2);
        // The original speeds it up after the step.
        match s.kind {
            Kind::Rocket if s.speed < ROCKET_SPEED_MAX => s.speed += 3,
            Kind::Shell => s.speed = (s.speed + 3).min(SHELL_SPEED_MAX),
            Kind::Flame if s.speed < FLAME_SPEED_MAX => s.speed += 2,
            _ => {}
        }
        let s = *s;
        let (bx, by) = ((s.x >> 21) as i32, (s.y >> 21) as i32);
        if !(1..=254).contains(&bx) || !(1..=254).contains(&by) {
            self.shots[i].alive = false;
            self.stats.expired += 1;
            return;
        }
        let by_player = s.owner.is_none();

        // A fence, a railing or a door stops it before anything behind.
        if st
            .map
            .shot_cross(s.layer, ox as i32, oy as i32, s.x as i32, s.y as i32)
        {
            match s.kind {
                Kind::Rocket | Kind::Shell => self.explode(st, ox, oy, s.layer, by_player),
                Kind::Bullet => self.splat(ox, oy, s.layer),
                Kind::Flame => {}
            }
            (st.say)(format!(
                "weapons: shot {i} stopped by a flat face at ({},{})",
                s.x >> FP,
                s.y >> FP
            ));
            self.shots[i].alive = false;
            self.stats.wall += 1;
            return;
        }

        // A shot fired on the run skips its shooter for a tick or two, but
        // not a car he is standing beside.
        let (mx, my) = (ox + ((s.x - ox) >> 1), oy + ((s.y - oy) >> 1));
        if s.grace > 0
            && (st.car_at(mx, my, s.layer).is_some() || st.car_at(s.x, s.y, s.layer).is_some())
        {
            self.shots[i].grace = 0;
        }
        let s = self.shots[i];
        let friends_bullet = s.kind == Kind::Bullet && st.peds.friend_shot(s.owner);
        if s.grace > 0 {
            self.shots[i].grace -= 1;
        } else if s.owner.is_some() && s.kind == Kind::Flame && self.hits_target(&s, ox, oy) {
            // Somebody else's flame on the player: on foot he catches and
            // it goes on through him (`ped_weapon.probe`); a car stops it.
            if self.target.is_some_and(|t| t.car.is_some()) {
                self.hurt.car_hits += 1;
                self.shots[i].alive = false;
                self.stats.car += 1;
                return;
            }
            self.hurt.burn += 1;
            if self.flame_hits(st, i, ox, oy) {
                return;
            }
        } else if s.owner.is_some()
            && s.kind != Kind::Flame
            && self.hits_target(&s, ox, oy)
            && (!friends_bullet || self.target.is_some_and(|t| t.car.is_some()))
        {
            // Somebody else's shot on the player: on foot it hits him, in
            // a car the car.
            if self.target.is_some_and(|t| t.car.is_some()) {
                self.hurt.car_hits += 1;
            } else {
                self.hurt.bullets += 1;
            }
            if s.kind.bursts() {
                self.explode(st, s.x, s.y, s.layer, false);
            } else {
                self.splat(s.x, s.y, s.layer);
            }
            self.shots[i].alive = false;
            return;
        } else if st.pickups.open_at(s.x, s.y, s.layer, 12, &mut *st.say) > 0 {
            if s.kind.bursts() {
                self.explode(st, s.x, s.y, s.layer, by_player);
            } else if s.kind == Kind::Bullet {
                self.splat(s.x, s.y, s.layer);
            }
            self.shots[i].alive = false;
            return;
        } else if s.kind == Kind::Flame {
            if self.flame_hits(st, i, ox, oy) {
                return;
            }
        } else if self.bullet_hits(st, i, ox, oy) {
            return;
        }

        // The block under it: a wall stops anything. Water does not: a shot
        // flies on over it until it meets something (the owner's call in
        // M6b; AmiGTA1 stops every shot on water, as a wall).
        let g = st.map.nav_ground(bx, by, s.layer);
        if g == ground::BUILDING {
            match s.kind {
                Kind::Rocket | Kind::Shell => {
                    self.explode(st, s.x, s.y, s.layer, by_player);
                    (st.say)(format!(
                        "weapons: {} burst on a wall at block ({bx},{by},{})",
                        s.kind.name(),
                        s.layer
                    ));
                    // One fire this side of the wall, a step back along its
                    // line (GTA8.EXE; AmiGTA1 adds one either side).
                    let (fx, fy, _, _) = axes(s.heading);
                    self.light(ox - fx * 40, oy - fy * 40, s.layer, WALL_FIRE_TICKS);
                }
                Kind::Bullet => {
                    self.splat(s.x, s.y, s.layer);
                    (st.say)(format!(
                        "weapons: bullet {i} hit a wall at ({},{}) block ({bx},{by},{})",
                        s.x >> FP,
                        s.y >> FP,
                        s.layer
                    ));
                }
                Kind::Flame => {}
            }
            self.shots[i].alive = false;
            self.stats.wall += 1;
            return;
        }

        // Ageing: a flame counts frames, a bullet ticks, a rocket or a
        // shell only turns its sprite over.
        let s = &mut self.shots[i];
        match s.kind {
            Kind::Flame => {
                s.frame += 1;
                if s.frame > FLAME_FRAMES {
                    s.alive = false;
                    self.stats.expired += 1;
                }
            }
            Kind::Rocket | Kind::Shell => {
                s.frame += 1;
                if s.frame > ROCKET_FRAMES {
                    s.frame = 1;
                }
            }
            Kind::Bullet => {
                if s.life > 0 {
                    s.life -= 1;
                    if s.life <= 0 {
                        s.alive = false;
                        self.stats.expired += 1;
                    }
                }
            }
        }
    }

    /// Did somebody else's shot reach the player this step?
    fn hits_target(&self, s: &Shot, ox: i64, oy: i64) -> bool {
        match self.target {
            Some(t) if t.car.is_some() => {
                self.target_within(s.x, s.y, s.layer, i64::from(s.speed / 2 + 2))
            }
            Some(_) => self.target_on_path(ox, oy, s.x, s.y, s.layer),
            None => false,
        }
    }

    /// A puff through the crowd: everybody it meets catches; a car stops
    /// it. True when it is spent.
    fn flame_hits(&mut self, st: &mut Street, i: usize, ox: i64, oy: i64) -> bool {
        let s = self.shots[i];
        let by_player = s.owner.is_none();
        let len = i64::from(s.speed / 2 + 2);
        for _ in 0..st.peds.p.len() {
            let Some(pi) = st
                .peds
                .hit_segment(ox, oy, s.heading, len, 2, s.layer, s.owner, false)
            else {
                break;
            };
            if st.peds.p[pi].burn > 0 {
                break;
            }
            // The flame pays as it catches him.
            let by = shooter(st.peds, s.owner);
            st.peds.burn(pi, ox, oy, false, Some(by));
            if by_player {
                let kind = st.peds.kill_kind(pi);
                st.score.event(kind, score::reason::BURNED);
                st.crime(crime::MURDER);
            }
            (st.say)(format!("weapons: flame caught ped {pi}"));
        }
        let Some(ci) = st.car_at(s.x, s.y, s.layer) else {
            return false;
        };
        let cars = st.cars;
        let c = &mut st.traffic.cars[ci];
        if c.invuln {
            return false;
        }
        c.damage += 15;
        c.player_kill |= by_player;
        let info = &cars[c.model];
        c.dmg_bits |= 1 << cars::panel_delta(info, c.x, c.y, c.face, s.x, s.y);
        let cop = info.model == traffic::COP_MODEL;
        if by_player {
            st.score.add(10);
            st.crime(crime::FIREARM);
            // A round into a police car is a wanted level on its own.
            if cop {
                st.force_level(1);
            }
        }
        self.shots[i].alive = false;
        self.stats.car += 1;
        true
    }

    /// A bullet or a rocket against the crowd, then the fleet. True when
    /// it is spent.
    fn bullet_hits(&mut self, st: &mut Street, i: usize, ox: i64, oy: i64) -> bool {
        let s = self.shots[i];
        let by_player = s.owner.is_none();
        let len = i64::from(s.speed / 2 + 2);
        if let Some(pi) = st.peds.hit_segment(
            ox,
            oy,
            s.heading,
            len,
            1,
            s.layer,
            s.owner,
            s.kind == Kind::Bullet,
        ) {
            if s.kind.bursts() {
                self.explode(st, s.x, s.y, s.layer, by_player);
                (st.say)(format!(
                    "weapons: {} burst on ped {pi} at ({},{})",
                    s.kind.name(),
                    s.x >> FP,
                    s.y >> FP
                ));
            } else {
                let by = shooter(st.peds, s.owner);
                st.peds.shoot(pi, s.heading, Some(by));
                let p = &st.peds.p[pi];
                let (px, py, back, kind) = (p.x, p.y, p.shot == 2, st.peds.kill_kind(pi));
                self.splat(px, py, s.layer);
                if by_player {
                    st.score.event(kind, score::reason::SHOT);
                    st.crime(crime::MURDER);
                }
                (st.say)(format!(
                    "weapons: bullet {i} hit ped {pi} at ({},{}) from {}",
                    px >> FP,
                    py >> FP,
                    if back { "behind" } else { "the front" }
                ));
            }
            self.shots[i].alive = false;
            self.stats.ped += 1;
            return true;
        }
        // Then the cars, half way along the step as well: a shot fired
        // from beside a car can cross its whole width in one step.
        let (mx, my) = (ox + ((s.x - ox) >> 1), oy + ((s.y - oy) >> 1));
        let Some(ci) = st
            .car_at(mx, my, s.layer)
            .or_else(|| st.car_at(s.x, s.y, s.layer))
        else {
            return false;
        };
        let (model, invuln) = (st.traffic.cars[ci].model, st.traffic.cars[ci].invuln);
        let cars = st.cars;
        let info = &cars[model];
        let cop = info.model == traffic::COP_MODEL;
        if s.kind.bursts() {
            // Written off where it was hit: it blows up on the next game
            // frame (its fuse unset, [`cars::HIT_FUSE`]), and pays then. A
            // hit pays nothing of its own in `GTA8.EXE` (a lone car the
            // rocket or the shell wrecks pays 100); AmiGTA1 adds 100 here.
            let c = &mut st.traffic.cars[ci];
            c.damage = cars::WRECKED;
            c.dmg_bits |= cars::DAMAGE_MASK;
            c.player_kill |= by_player;
            self.explode(st, s.x, s.y, s.layer, by_player);
            if by_player {
                st.crime(crime::FIREARM);
                if cop {
                    st.force_level(1);
                }
            }
            (st.say)(format!(
                "weapons: {} burst on car {ci} (model {})",
                s.kind.name(),
                model
            ));
        } else if !invuln {
            let c = &mut st.traffic.cars[ci];
            c.damage += bullet_damage(info, c.damage);
            c.player_kill |= by_player;
            c.dmg_bits |= 1 << cars::panel_delta(info, c.x, c.y, c.face, s.x, s.y);
            let (damage, bits) = (c.damage, c.dmg_bits);
            self.splat(s.x, s.y, s.layer);
            if by_player {
                st.score.add(10);
                st.crime(crime::FIREARM);
                if cop {
                    st.force_level(1);
                }
            }
            (st.say)(format!(
                "weapons: bullet {i} hit car {ci} (model {model}) at ({},{}), damage {damage}, panels {bits:04x}",
                s.x >> FP,
                s.y >> FP
            ));
        }
        self.shots[i].alive = false;
        self.stats.car += 1;
        true
    }

    pub fn sim_hash(&self, h: &mut StateHasher) {
        for s in &self.shots {
            h.bool(s.alive);
            if s.alive {
                h.bytes(&s.x.to_le_bytes());
                h.bytes(&s.y.to_le_bytes());
                for v in [
                    s.layer,
                    s.heading,
                    s.kind as i32,
                    s.speed,
                    s.frame,
                    s.life,
                    s.grace,
                ] {
                    h.i32(v);
                }
                h.i32(s.owner.map_or(-1, |o| o as i32));
            }
        }
        for s in &self.splats {
            h.i32(s.ticks);
        }
        h.u32(self.splat_next as u32);
        for b in &self.blasts {
            h.i32(b.frame);
            h.i32(b.tick);
        }
        for f in &self.fires {
            h.bytes(&f.x.to_le_bytes());
            h.bytes(&f.y.to_le_bytes());
            for v in [f.layer, f.ticks, f.frame, f.frame_tick] {
                h.i32(v);
            }
        }
        let t = self.target;
        h.bool(t.is_some());
        if let Some(t) = t {
            h.bytes(&t.x.to_le_bytes());
            h.bytes(&t.y.to_le_bytes());
            h.i32(t.layer);
        }
        let u = self.hurt;
        for v in [u.bullets, u.car_hits, u.blast, u.burn] {
            h.i32(v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ped_weapons_number_their_guns_as_the_crates_do() {
        // `ped_weapon.probe`: 3 fires rockets, 4 flames; none given, a pistol.
        let want = [
            weapon::PISTOL,
            weapon::PISTOL,
            weapon::MACHINE_GUN,
            weapon::ROCKET,
            weapon::FLAME,
        ];
        for (n, w) in want.into_iter().enumerate() {
            assert_eq!(ped_gun(n as u8), w, "PED_WEAPON {n}");
        }
    }

    #[test]
    fn the_cycle_skips_empty_guns_both_ways() {
        let mut a = Arms::default();
        a.cycle(true);
        assert_eq!(a.weapon, weapon::FIST);
        a.ammo[weapon::ROCKET] = 2;
        a.ammo[weapon::FLAME] = 1;
        a.cycle(true);
        assert_eq!(a.weapon, weapon::ROCKET);
        a.cycle(true);
        assert_eq!(a.weapon, weapon::FLAME);
        a.cycle(true);
        assert_eq!(a.weapon, weapon::FIST);
        a.cycle(false);
        assert_eq!(a.weapon, weapon::FLAME);
    }

    #[test]
    fn there_is_a_weapon_to_change_to_only_with_a_loaded_gun() {
        let mut a = Arms::default();
        assert!(!a.can_cycle());
        a.give(weapon::PISTOL, 5);
        // The fist is a choice from the gun, and the gun from the fist.
        assert!(a.can_cycle());
        a.cycle(true);
        assert_eq!(a.weapon, weapon::FIST);
        assert!(a.can_cycle());
        a.disarm();
        assert!(!a.can_cycle());
    }

    #[test]
    fn the_machine_gun_fires_five_shots_a_unit_then_falls_back() {
        let mut a = Arms::default();
        a.give(weapon::PISTOL, 1);
        a.give(weapon::MACHINE_GUN, 2);
        a.fire_held = true;
        let mut shots = 0;
        for _ in 0..40 {
            if let Some(Trigger::Shot(_)) = a.tick(true, true) {
                shots += 1;
                if a.spent() {
                    break;
                }
            }
        }
        assert_eq!(shots, 10);
        assert_eq!(a.weapon, weapon::PISTOL);
        assert_eq!(a.ammo[weapon::MACHINE_GUN], 0);
    }

    #[test]
    fn a_punch_lands_eight_ticks_after_it_is_thrown_and_repeats_while_held() {
        let mut a = Arms {
            fire_held: true,
            ..Arms::default()
        };
        let mut events = Vec::new();
        for t in 0..60 {
            if let Some(e) = a.tick(t < 30, true) {
                events.push((t, e));
            }
        }
        assert_eq!(
            events,
            [
                (0, Trigger::Swing),
                (8, Trigger::Blow),
                (24, Trigger::Swing),
                (32, Trigger::Blow),
            ]
        );
    }

    #[test]
    fn a_tap_between_weapon_steps_latches_until_the_next_step_unless_cancelled() {
        let mut a = Arms::default();
        a.give(weapon::PISTOL, 5);

        // One-tick tap on a non-gun_step tick latches through release until gun_step.
        a.fire_held = true;
        assert_eq!(a.tick(true, false), None);
        a.fire_held = false;
        assert_eq!(a.tick(true, false), None);
        assert_eq!(a.tick(true, true), Some(Trigger::Shot(weapon::PISTOL)));
        assert!(!a.spent());

        // Fast-forward cooldown.
        for _ in 0..10 {
            a.tick(true, true);
        }

        // Becoming unable to shoot before the weapon step cancels the latch.
        a.fire_held = true;
        assert_eq!(a.tick(true, false), None);
        a.fire_held = false;
        assert_eq!(a.tick(false, true), None);
        assert_eq!(a.tick(true, true), None);

        // Switching to fists cancels a latched shot too.
        a.fire_held = true;
        assert_eq!(a.tick(true, false), None);
        a.fire_held = false;
        a.weapon = weapon::FIST;
        assert_eq!(a.tick(true, false), None);
        a.weapon = weapon::PISTOL;
        assert_eq!(a.tick(true, true), None);
    }

    #[test]
    fn gun_cooldown_steps_only_on_gun_step_even_while_switched_to_fist() {
        let mut a = Arms::default();
        a.give(weapon::PISTOL, 10);
        a.fire_held = true;
        assert_eq!(a.tick(true, true), Some(Trigger::Shot(weapon::PISTOL)));
        assert!(!a.spent());
        assert_eq!(a.cool, cooldown(weapon::PISTOL));

        // Non-gun_step ticks never advance gun cooldown.
        for _ in 0..20 {
            assert_eq!(a.tick(true, false), None);
        }
        assert_eq!(a.cool, 10);

        // Switching to fists still ticks cooldown down on gun_step ticks.
        a.fire_held = false;
        a.weapon = weapon::FIST;
        for _ in 0..5 {
            assert_eq!(a.tick(true, true), None);
        }
        a.weapon = weapon::PISTOL;
        assert_eq!(a.cool, 5);

        a.fire_held = true;
        for _ in 0..4 {
            assert_eq!(a.tick(true, true), None);
        }
        assert_eq!(a.cool, 1);
        assert_eq!(a.tick(true, true), Some(Trigger::Shot(weapon::PISTOL)));
    }

    #[test]
    fn a_shot_needs_a_gun_and_a_free_slot() {
        let mut w = Weapons::default();
        assert!(!w.fire(weapon::FIST, 0, 0, 2, 0, false, None));
        for _ in 0..MAX_SHOTS {
            assert!(w.fire(weapon::PISTOL, 0, 0, 2, 0, false, None));
        }
        assert!(!w.fire(weapon::PISTOL, 0, 0, 2, 0, false, None));
        assert_eq!(w.alive(), MAX_SHOTS);
        // The standing bullet starts a pixel behind him: facing north,
        // a pixel south.
        assert_eq!((w.shots[0].x, w.shots[0].y), (0, 1 << 16));
    }

    #[test]
    fn a_bullet_hits_the_player_on_foot_only_near_his_centre() {
        // GTA8.EXE: a gunman's bullet 3 px off missed him, one dead on
        // killed him (`gang_fire_22`). A step of 15 px west, past him at
        // (100,100), `off` px south of his centre.
        let mut w = Weapons::default();
        w.set_target(Target {
            x: 100 << FP,
            y: 100 << FP,
            layer: 2,
            car: None,
        });
        let passes = |off: i64| {
            let y = (100 + off) << FP;
            w.target_on_path(108 << FP, y, 93 << FP, y, 2)
        };
        assert!(passes(0));
        assert!(passes(2));
        assert!(!passes(3));
        assert!(!passes(-3));
        assert!(!passes(7), "ppc-sim's old 7 px mark");
        // Not his layer: no hit.
        assert!(!w.target_on_path(108 << FP, 100 << FP, 93 << FP, 100 << FP, 3));
    }
}
