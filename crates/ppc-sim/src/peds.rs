//! Pedestrians: the crowd on the pavements, and everybody else on foot who
//! is not the player.
//!
//! After AmiGTA1's `gta_peds.c` (MIT), in its units and with its numbers.
//! A ped walks straight along a heading, and a few rules bend it:
//!
//! - a gait taken from a wheel all peds share (wander, brisk, jog, a short
//!   blip, or a rest), each for a random time;
//! - a wobble of up to 8 steps, its sign alternating;
//! - three quarters of a block before the pavement ends, a turn towards the
//!   pavement to one side;
//! - a road is only stepped onto with pavement a block and a half beyond
//!   it; a ped who finds himself on the road runs away from the point where
//!   he stepped on;
//! - at a block the map marks as a light, now and then, a wait at the kerb
//!   for the cars along his line to have the green, then a run across.
//!
//! People are born one block outside the view, on the side the player is
//! heading for, mostly walking in, and are let go once they have been out
//! of the view (grown by two blocks) for 45 ticks.
//!
//! AmiGTA1 departs from the original in four places so that people do not
//! pile up at corners: the corner target is spread over the pavement, close
//! neighbours sidestep and are pushed apart, nobody rests within sight of a
//! corner, and a T-junction is a coin toss per ped. We keep all four, so
//! the oracle can check us (`docs/PARITY.md`).
//!
//! Ours, beyond AmiGTA1: passers-by turn at a car standing in their way
//! ([`CarBody`]), as measured in `GTA8.EXE`, where AmiGTA1's walk through
//! it; a ped who ends up in the water drowns as the player does (AmiGTA1's peds stand on it); the pool is sized to the view
//! ([`Peds::cap_for`]); and the sidestep's quarter-turn bend comes off
//! again before his next tick and is given up once that side is walled,
//! where AmiGTA1's piled up into a spin on the spot or flicked back and
//! forth along a kerb. The oracle runs AmiGTA1's crowd with the same fix
//! (`tools/oracle/ped_sidestep.pl`).
//!
//! The police on foot, the script's own people and gunmen are AmiGTA1's
//! too; their brain is here, and what sets them going comes with M6 and M7.
//!
//! The Hare Krishnas (AmiGTA1 <https://github.com/angree/AmiGTA1> has none;
//! behavior determined from DOSBox-X frame captures, RAM-dump probes
//! (`krishna_walk.probe`), `ENGLISH.FXT` (`8787` `GOURANGA!`), and the
//! Carnage3D (<https://github.com/codenamecpp/carnage3d>) remap list,
//! verified in `docs/M6B_PROBES.md` and `docs/M6B_KRISHNA_TEST_PLAN.md`):
//!
//! - **The line.** The 100th passer-by made since the level began or the
//!   last leader died becomes a leader in orange (remap 143), and six
//!   followers are made on his spot, each following the one made before
//!   him. There is only ever one line, and while its leader lives it is
//!   never let go.
//! - **Walking.** The leader walks as any passer-by. Each follower walks
//!   the trail of the one in front, about a third of a block behind, so
//!   the line takes its corners where the leader did and keeps its gaps
//!   (K9).
//! - **The player.** When the first person within half a block of the
//!   leader is the player on foot, the leader follows him instead, and the
//!   line with him. He lets go when the player gets into a car (ours).
//! - **Deaths.** A follower who dies leaves a gap the one behind closes.
//!   When the leader dies the rest scatter, and the count starts again.
//!   Every one of them, scattered or not, scores as a Krishna
//!   ([`crate::score::kind::KRISHNA`]).

use ppc_fixed::fx::{BLOCK_PX, BLOCK_SHIFT, FP};
use ppc_fixed::trig::{cos, dir16, sin};
use ppc_formats::style::CarInfo;

use crate::cars;
use crate::hash::{SimHash, StateHasher};
use crate::map::{SimMap, ground};
use crate::player::{RUN_SPEED, frames};
use crate::score;
use crate::view::{SimView, ZOOM_MAX};

/// AmiGTA1's pool, at its view ([`SimView::AMIGTA1`]).
pub const AMIGTA1_PEDS: usize = 12;
/// The game's crowd cap at rest ([`SimView::GAME`]).
pub const GAME_PEDS_REST: usize = 32;
/// Maximum crowd cap when the camera zooms out at speed.
pub const GAME_PEDS_MAX: usize = 45;
/// Pavement blocks in view that carry one ambient ped in the game's crowd: a
/// view of water and rooftops gets a thin crowd however big its cap.
const PAVEMENT_PER_PED: usize = 4;
/// A spawn is refused when this many living peds already stand within
/// [`CROWD_RADIUS`] blocks of it, so no one strip of pavement takes the crowd.
const CROWD_LIMIT: usize = 2;
/// Blocks, either way, a spawn looks around for [`CROWD_LIMIT`].
const CROWD_RADIUS: i64 = 3;
/// Candidate edge attempts per tick while refilling the larger game crowd.
const SPAWN_TRIES: usize = 4;
/// Extra block margin past the view before an off-screen Krishna line retires.
const KRISHNA_RETIRE_MARGIN: i32 = 16;
/// The traffic and drowning seed (AmiGTA1's `gta_peds_init` call).
pub const SEED: u64 = 777;

/// One speed unit: a quarter of the player's run, 16.16 px a tick.
const UNIT: i64 = RUN_SPEED as i64 / 4;
const WALK_TICKS: i32 = 7;
const RUN_TICKS: i32 = 4;

/// The original's dress list, handed out in turn: GRY remap tables.
pub const REMAPS: [u8; 22] = [
    39, 40, 41, 132, 133, 134, 136, 137, 138, 139, 140, 177, 178, 179, 180, 181, 182, 183, 184,
    185, 186, 187,
];

/// Lying after being thrown out of a car (the generic drop).
pub const STUN_TICKS: i32 = 125;
/// A ped's brain: what he is doing.
pub mod mode {
    pub const FLEE: i32 = 1;
    pub const IDLE: i32 = 2;
    /// A policeman on foot after the player.
    pub const COP: i32 = 3;
    /// At a lit crossing: waiting, then across.
    pub const CROSS: i32 = 4;
    /// Put there by the script; stays.
    pub const MISSION: i32 = 5;
    /// The script's: after a target.
    pub const HUNT: i32 = 6;
    /// The script's: walking to a point.
    pub const SENDTO: i32 = 7;
    /// A Hare Krishna after the one in front, or the leader after the
    /// player (the original's mode 4 with a target).
    pub const FOLLOW: i32 = 8;
}

/// A ped's part in the Hare Krishna line (the original's AI types).
pub mod line {
    pub const NONE: u8 = 0;
    /// Type 21.
    pub const LEADER: u8 = 1;
    /// Type 22.
    pub const FOLLOWER: u8 = 2;
    /// Type 42: left when the leader died.
    pub const LEADERLESS: u8 = 3;
}

/// The passer-by count that starts a line (observed in `krishna_walk.probe`
/// RAM dumps).
pub const KRISHNA_AT: u32 = 100;
/// Followers spawned on the leader's spot (observed in `special_groups_walk.probe`
/// and `krishna_walk.probe`).
pub const KRISHNA_FOLLOWERS: usize = 6;
/// The orange robes (from Carnage3D's remap list,
/// <https://github.com/codenamecpp/carnage3d>, and `krishna_walk.probe`).
pub const KRISHNA_REMAP: i32 = 143;
/// How far a follower keeps behind the one in front, px: about a third of
/// a block (`krishna_walk.probe`, frames `f053`, `f060`).
const FOLLOW_GAP_PX: i64 = 10;
/// The box either side of the leader, px, in which the first person he
/// finds may be the player: the original's 0x20 of its 64.
const LEADER_SEES_PX: i64 = 16;
/// A line member's trail: a point every few px he walks, the last few.
const CRUMB_PX: i32 = 4;
const CRUMBS: usize = 4;
/// How he walks.
pub mod sub {
    pub const WANDER: i32 = 2;
    pub const BRISK: i32 = 4;
    pub const JOG: i32 = 5;
    pub const BLIP: i32 = 7;
    pub const STAND: i32 = 8;
    pub const VEER_L: i32 = 9;
    pub const VEER_R: i32 = 10;
}

const COP_ARREST_PX: i64 = 10;
/// How far from him a policeman fires: his screen's edge, about 3 blocks
/// either side and 2 above and below (owner, 3 heads, on foot), in world
/// px of 32 to a block. It was 3 and 2 times 64, 6 and 4 blocks.
const COP_FIRE_X_PX: i64 = 3 * BLOCK_PX as i64;
const COP_FIRE_Y_PX: i64 = 2 * BLOCK_PX as i64;
const COP_PULL_TICKS: i32 = 20 + 6 * 4;
const COP_DOOR_PX: i64 = 6;
pub const COP_ARREST_WAIT: i32 = 90;
pub const COP_EXIT_TICKS: i32 = 16;

const FIRE_FRAMES: i32 = 8;
const FIRE_FRAME_TICKS: i32 = 6;
const SHOT_STATES: i32 = 4;
const SHOT_STATE_TICKS: i32 = 4;
const FALL_TICKS: i32 = 12;
const PUNCH_DOWN_TICKS: i32 = 80;
const PULL_STATES: i32 = 6;
const PULL_TICKS: i32 = 4;
const PULL_DOWN_TICKS: i32 = 21 * PULL_TICKS;
const CORPSE_TICKS: i32 = 1500;
/// A ped set alight burns to death in this many ticks.
pub const BURN_TICKS: i32 = 100;
/// The player's car kills the people it hits at this speed or more, five
/// units (16.16 px a physics step); slower, it shoves them aside.
pub const RUN_OVER_SPEED: i64 = 5 * 32768;
/// A frightened ped runs at least this long before the pavement may calm
/// him.
const PANIC_TICKS: i32 = 150;
/// The original's punch counter (`GTA8.EXE` `0xf82ec..0xf84b6`): steps 0..9
/// land, step 10 is the victim's counter-punch, which also resets the wheel
/// to 0 (steps 11 and 12 are only reached by whiffs, which AmiGTA1's wheel
/// of 13 let it do; here a punch that meets somebody never gets there).
const PUNCH_WHEEL: i32 = 11;
const PUNCH_LANDS: i32 = 10;

/// What a punch did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Punch {
    /// Met nobody.
    Nobody,
    /// Knocked ped `i` down.
    Down(usize),
    /// Ped `i` hit back: it turns to face the puncher, who goes down for
    /// about two seconds with no harm done.
    Counter(usize),
}
const RETIRE_TICKS: i32 = 45;

const APART_PX: i64 = 5;
const DODGE_TICKS: i32 = 24;
const LEAVE_TICKS: i32 = 100;
const DODGE_TURN: i32 = 64;
/// How far from a car's side a passer-by keeps, px, and how far ahead he
/// sees it.
const CAR_MARGIN: i64 = cars::PED_CAR_MARGIN as i64;
const CAR_LOOK: i64 = 4;
/// For this many ticks after he turned at a car he turns the same way at it.
const CAR_TICKS: i32 = 40;
/// `dodge_side` of one who turned left at a car; negated, right. A
/// sidestep's is 1 or -1.
const ROUND_CAR: i32 = 2;

/// Ticks a ped lasts under water: the player's 100 health at 3 every
/// other tick.
pub const DROWN_TICKS: i32 = 67;

/// The pull out of a car: along the body and out from the flank, px, per
/// state.
const PULL_ALONG: [i64; 6] = [-1, -1, -2, -3, -4, -4];
const PULL_LAT: [i64; 6] = [-3, 0, 2, 2, 2, 2];

/// Ped sprite frames beyond the player's: the fall, lying, the bodies and
/// the pull's.
pub mod frame {
    pub const FALL_FIRST: u16 = 38;
    pub const LIES: u16 = 42;
    pub const BODY: u16 = 43;
    pub const BODY_BACK: u16 = 44;
    /// The second set, a policeman's.
    pub const COP_SET: u16 = 0xbd;
}

/// One person.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Ped {
    /// 16.16 world px.
    pub x: i64,
    pub y: i64,
    pub layer: i32,
    /// Walking heading, 0..256.
    pub angle: i32,
    /// Within the walk or run cycle.
    pub frame: i32,
    pub frame_tick: i32,
    /// GRY remap table: what he wears. 0 is the sprite's own colours.
    pub remap: i32,
    pub alive: bool,
    pub mode: i32,
    /// The script's name for him, 0 for the crowd.
    pub serial: u64,
    /// The script's own: never let go.
    pub mission: bool,
    /// 2 while an ambulance is coming for him.
    pub svc_q: u8,
    hunt_pl: bool,
    gang: u8,
    gang_miss: u8,
    gang_burst: bool,
    gang_cool: i32,
    send_speed: i32,
    pub sub: i32,
    /// 0..4, a quarter of a run each.
    pub speed: i32,
    timer: i32,
    wobble: i32,
    /// Where he is walking to, 0 for nowhere.
    tx: i64,
    ty: i64,
    /// Where he is running from.
    gx: i64,
    gy: i64,
    stuck: i32,
    dodge: i32,
    dodge_side: i32,
    /// The turn the sidestep put on his heading this tick, taken off again
    /// before his next tick's aim (ours: AmiGTA1 leaves it on, and a man
    /// whose mode does not re-aim him every tick turned another quarter
    /// every tick and spun on the spot).
    bent: i32,
    /// The block he was last in and how long he has wanted out of it.
    blk_x: i32,
    blk_y: i32,
    blk_ticks: i32,
    offscreen: i32,
    flee_aim: i32,
    /// Ticks left lying, alive.
    pub down: i32,
    pub corpse: bool,
    pub bled: bool,
    /// Being pulled out of a car: the state 0..6, or -1.
    pub pull: i32,
    pull_tick: i32,
    pull_cx: i64,
    pull_cy: i64,
    pull_face: i32,
    pull_model: usize,
    /// Shot: 1 from the front, 2 from behind.
    pub shot: i32,
    pub shot_step: i32,
    shot_tick: i32,
    pub shot_dir: i32,
    /// Knocked down, falling back.
    pub fall: i32,
    panic: i32,
    /// Ticks left alight.
    pub burn: i32,
    pub burn_frame: i32,
    burn_tick: i32,
    /// Set alight by the player's blast: his death pays as burnt.
    burn_owed: bool,
    pub cop: bool,
    /// The police uniform without the police brain.
    pub uniform: bool,
    pub weapon: u8,
    arrest: bool,
    cop_cool: i32,
    pub arrest_wait: i32,
    shoot_req: bool,
    shoot_angle: i32,
    execute: bool,
    post: bool,
    pub exit_wait: i32,
    pub pulling: i32,
    /// A shout this cop has yet to make, the VOCALCOM kind (`0x15` the arrest); taken by the world.
    #[serde(default)]
    shout: u8,
    cross_axis_x: bool,
    /// Ticks under water, 0 when dry (ours).
    pub drown: i32,
    /// Blood footprints left after walking through a blood pool.
    pub blood_steps: i32,
    pub blood_x: i64,
    pub blood_y: i64,
    /// His part in the Hare Krishna line ([`line`]).
    pub line: u8,
    /// The slot of the one he follows in the line, -1 for none.
    pub ahead: i32,
    /// The line's leader, following the player.
    pub on_player: bool,
    /// His trail, px: a point every [`CRUMB_PX`] he walks, the oldest at
    /// `crumb_at`.
    #[serde(with = "serde_big_array::BigArray")]
    crumbs: [(i32, i32); CRUMBS],
    crumb_at: u8,
}

impl Ped {
    /// The ped sheet frame to draw him with, before the policeman's set.
    pub fn sprite_frame(&self) -> u16 {
        let f = if self.pull >= 0 {
            match self.pull {
                0..=2 => 80,
                3 => 46,
                _ => 45,
            }
        } else if self.corpse {
            if self.shot == 2 {
                frame::BODY_BACK
            } else {
                frame::BODY
            }
        } else if self.shot != 0 {
            match (self.shot, self.shot_step < 3) {
                (2, true) => 14,
                (2, false) => 41,
                (_, true) => 38,
                (_, false) => 39,
            }
        } else if self.fall > 0 {
            frame::FALL_FIRST
        } else if self.down > 0 {
            frame::LIES
        } else if self.speed == 0 {
            frames::STAND
        } else {
            let first = if self.speed >= 3 {
                frames::RUN_FIRST
            } else {
                frames::WALK_FIRST
            };
            first + self.frame as u16
        };
        if self.cop || self.uniform {
            f + frame::COP_SET
        } else {
            f
        }
    }

    /// Is he in the middle of a sidestep?
    pub fn dodging(&self) -> bool {
        self.dodge > 0 && !self.rounding()
    }

    /// Has he just turned at a car?
    fn rounding(&self) -> bool {
        self.dodge > 0 && self.dodge_side.abs() == ROUND_CAR
    }

    /// Is he drawn? Not while under water.
    pub fn shown(&self) -> bool {
        self.alive && self.drown == 0
    }

    /// A living leader or follower of the Hare Krishna line.
    pub fn in_line(&self) -> bool {
        self.alive && !self.corpse && matches!(self.line, line::LEADER | line::FOLLOWER)
    }

    /// What killing him scores as: a Hare Krishna, scattered or not, or a
    /// passer-by.
    pub fn score_kind(&self) -> u8 {
        if self.line == line::NONE {
            score::kind::CIVILIAN
        } else {
            score::kind::KRISHNA
        }
    }

    /// Lay a point of his trail once he is [`CRUMB_PX`] past the last.
    fn drop_crumb(&mut self) {
        let here = ((self.x >> FP) as i32, (self.y >> FP) as i32);
        let last = self.crumbs[(usize::from(self.crumb_at) + CRUMBS - 1) % CRUMBS];
        if (here.0 - last.0).abs().max((here.1 - last.1).abs()) >= CRUMB_PX {
            self.crumbs[usize::from(self.crumb_at)] = here;
            self.crumb_at = ((usize::from(self.crumb_at) + 1) % CRUMBS) as u8;
        }
    }
}

/// Counts for the log and the tests; nothing reads them back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PedStats {
    pub spawned: u64,
    pub runover: u64,
    pub killed: u64,
    pub crossings: u64,
    pub crossed: u64,
    pub drowned: u64,
    pub cops_killed: u64,
    pub shot: u64,
    pub punched: u64,
}

/// Who dealt a ped his death, as `IS_GOAL_DEAD`'s `p4` asks (the
/// original's ped +0x54). Trains, fires and drowning kill nobody's way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Killer {
    Player,
    /// A ped's bullet or flame, by the shooter's serial (0 for the crowd).
    Ped(u64),
}

/// The script's flee type (`CHANGE_PED_TYPE`'s `p4`): he runs from his
/// goal for good (`ped_decls.probe`: the original's mode 1 until he met
/// the arena's wall).
pub const TYPE_FLEE: u8 = 7;

/// The original's AI type for a script's ped type (`CHANGE_PED_TYPE`'s
/// `p4`, or a `PED` or `FUTUREPED` declaration's first number), as
/// GTA8.EXE's RAM shows it for every type the stock scripts use
/// (`ped_score.sh`, `ped_decls.probe`, `ped_on_types.probe`;
/// docs/M6B_PROBES.md, CHANGE_PED_TYPE numbering and score). Any other
/// keeps a passer-by's 25.
pub fn ai_type(script_type: u8) -> u8 {
    match script_type {
        1 | 21 => 24,
        2 => 53,
        6 => 36,
        8 | 24 => 28,
        // Only a `FUTUREPED`'s ([102]'s 168-170, retyped at once).
        9 => 34,
        10 => 35,
        11 => 49,
        12 => 48,
        13 => 57,
        22 => 26,
        23 => 27,
        25 => 29,
        26 => 30,
        41 => 41,
        42 => 44,
        44 => 43,
        45 => 45,
        46 => 47,
        _ => 25,
    }
}

/// What killing a ped of the original's AI type `ai` scores as: the table
/// in docs/M6B_PROBES.md §5, special ped groups, with the awards
/// `ped_score.sh` measured where they differ from it: 48 pays five times a
/// doubling type's, and the class §5 reads as a flat 10,000 (41, 43, 44,
/// 45, 47 and 49 measured) pays nothing.
pub fn ai_score_kind(ai: u8) -> u8 {
    use score::kind;
    match ai {
        21 | 22 | 42 => kind::KRISHNA,
        23 => kind::TYPE_8,
        24 | 26..=30 => kind::TYPE_9,
        31..=33 | 39 | 40 | 50 | 51 | 55 => kind::TYPE_2,
        48 => kind::AI_48,
        41 | 43..=47 | 49 => kind::UNPAID,
        _ => kind::CIVILIAN,
    }
}

/// What killing `p` scores as: a Hare Krishna by his line, a ped the
/// script typed by his original AI type, anybody else a passer-by.
fn kill_kind(p: &Ped, types: &std::collections::BTreeMap<u64, u8>) -> u8 {
    if p.line != line::NONE {
        return score::kind::KRISHNA;
    }
    match types.get(&p.serial) {
        Some(&t) if p.serial != 0 => ai_score_kind(ai_type(t)),
        _ => score::kind::CIVILIAN,
    }
}

/// Whose side a script's armed ped is on, as Carnage3D's `docs/ped.txt`
/// (Cerbera's study of mission peds) has it: the enemy's guards and
/// assassins (1, 8, 11 to 13, 21 to 40) and the player's friends (41 to
/// 46). Everybody else, the script's other people and the passers-by, is
/// on nobody's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Neutral,
    Enemy,
    Friend,
}

/// The side a script's type `script_type` puts a ped on ([`Side`]).
pub fn side(script_type: u8) -> Side {
    match script_type {
        1 | 8 | 11..=13 | 21..=40 => Side::Enemy,
        41..=46 => Side::Friend,
        _ => Side::Neutral,
    }
}

/// A moving script goal for aiming a gun or walking to a driver seat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Aim {
    /// The ped with this serial.
    Ped(u64),
    /// The car with this serial.
    Car(u64),
}

/// A standing gunman (script types 1, 11, 12, 21 to 23, 41 to 43) fires
/// pairs: the second shot this many ticks after the first, 15 game frames
/// (642 ms; `gang_fire_21`, `gang_fire_22`, docs/M6B_PROBES.md, gang
/// roles), AmiGTA1's count.
const GANG_PAIR_GAP: i32 = 30;

/// And the next pair this many ticks after the second shot: 50 frames
/// (2.14 s), so a pair every 65 (`gang_fire_21`), AmiGTA1's count.
const GANG_PAIR_COOL: i32 = 100;

/// A closing gunman's (8, 13, 24 to 40, 44 to 46) ticks between shots once
/// he is near (half a block on foot, a block and a half from a car), and
/// from farther off: AmiGTA1's, about 0.7 s and 9 s, which the owner
/// confirms (2026-12-12).
const GANG_CLOSE_NEAR_COOL: i32 = 32;
const GANG_CLOSE_FAR_COOL: i32 = 430;

/// A closing gunman's wait after coming back into the box round the player
/// (about 2 s); a standing one fires at once. AmiGTA1's.
const GANG_REAPPEAR_WAIT: i32 = 100;

/// How far a gunman may be from the player, east-west and north-south in
/// world px (32 to a block), and still fire: the view at rest (about 2.96
/// by 1.85 blocks each way) and some 1.25 blocks more. A standing gunman
/// fired from 4 blocks east and 3 north, never from 4.3 east or 3.5 north
/// (`gang_fire_<type>_e40`, `_e43`, `_e46`, `_n30`, `_n35`); 2.5 blocks
/// north, out of view, he shot the player dead (`gang_fire_offscreen`).
/// AmiGTA1's box, ±190 by ±120 px, is wider: about 5.9 by 3.75 blocks.
const GANG_REACH_X: i64 = 135;
const GANG_REACH_Y: i64 = 99;

/// Which way the `n`th shot (from 0) at someone on foot misses, for a
/// gunman of `miss` px, as heading steps: -1 turned back (a shot fired west
/// passes south of the man), 1 turned on (north of him), 0 dead on. The
/// count is shared by every gunman (`Peds::gang_aim`), as AmiGTA1's is.
///
/// `gang_fire_21`/`_22` (at the player) and `gang_fire_peds_21`/`_22` (at
/// one script man after another, 60 shots each) saw the side change with
/// each pair of shots, the first pair back, and some shots, otherwise on
/// that side, true: with 4 px of miss every 4th shot (the second of every
/// other pair), with 8 px the 4th, the 11th and every 14th after it. The
/// same run with the gunman made 11 frames later fired the same order. The
/// rule behind the 8 px times was not found: they are the measured ones.
/// AmiGTA1 turns every other shot each way and aims true once in 12 (8 px)
/// or 7 (4 px).
fn gang_aim_side(n: i32, miss: u8) -> i32 {
    let k = n + 1;
    let true_aim = if miss >= 8 {
        k == 4 || (k >= 11 && (k - 11) % 14 == 0)
    } else {
        k % 4 == 0
    };
    if true_aim {
        0
    } else if (n / 2) % 2 == 0 {
        -1
    } else {
        1
    }
}

/// `Peds::gang_aim` runs on to here, then back by [`GANG_AIM_WRAP`]: past
/// the 8 px gunmen's first two true shots, both orders repeat in 28.
const GANG_AIM_TOP: i32 = 11 + 28;
const GANG_AIM_WRAP: i32 = 28;

/// The ticks between a standing gunman's flame puffs: one about every
/// 2.2 s (`ped_weapon.probe`, docs/M6B_PROBES.md, PED_WEAPON).
pub const FLAME_STAND_COOL: i32 = 110;

/// The ticks between a closing gunman's flame puffs once he is near: a
/// stream, about as dense as the player's held flamethrower
/// (`ped_weapon.probe`).
pub const FLAME_STREAM_COOL: i32 = 2;

/// `PED_WEAPON`'s number for the flamethrower: the crates' numbering, 1
/// pistol, 2 machine gun, 3 rocket, 4 flamethrower; 0 is the gunmen's
/// default pistol (`ped_weapon.probe`).
pub const WEAPON_FLAME: u8 = 4;

/// What a script's ped type is after (`CHANGE_PED_TYPE`'s `p5`, or a `PED`
/// declaration's leader), in 16.16 world px.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goal {
    None,
    Player,
    /// Another ped, by slot, where he is now.
    Ped {
        slot: usize,
        x: i64,
        y: i64,
    },
    /// A car the script made, by serial, where it is now.
    Car {
        serial: u64,
        x: i64,
        y: i64,
    },
    /// A place (or a car or ped not made).
    Point {
        x: i64,
        y: i64,
    },
}

/// The pool, and what every ped shares.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Peds {
    pub p: Vec<Ped>,
    next_serial: u64,
    rng: u64,
    view_hw: i32,
    view_hh: i32,
    player_angle: i32,
    player_moving: bool,
    gait_wheel: i32,
    spawn_edge: i32,
    spawn_dir: i32,
    remap_next: usize,
    fidget: bool,
    spawned_since_retire: bool,
    punch_wheel: i32,
    // The player, for the police on foot.
    pl_x: i64,
    pl_y: i64,
    pl_layer: i32,
    pl_in_car: bool,
    pl_door_x: i64,
    pl_door_y: i64,
    pl_slow: bool,
    pl_hl: i64,
    pl_hw: i64,
    pl_face: i32,
    /// The slot the last pull, knock-off or spawn used.
    pub last: Option<usize>,
    cross_rr: i32,
    pub cop_shoot: i32,
    /// He has done a crime, so a cop at his car door pulls him out.
    cop_pulls_out: bool,
    /// The gunmen's shots at men on foot so far, shared ([`gang_aim_side`]).
    gang_aim: i32,
    /// AmiGTA1's alternating side, no longer used (the aim order is
    /// `gang_aim`'s); kept so that saved checkpoints keep their layout.
    gang_side: bool,
    pub stats: PedStats,
    /// The crowd's size: the spawner fills the pool up to here. A line
    /// may take a few slots more ([`Peds::spawn_line`]).
    cap: usize,
    /// Passers-by made since the level began or the last leader died
    /// (observed via `krishna_walk.probe` RAM dumps).
    pub made: u32,
    /// The line's leader while he lives.
    pub leader: Option<usize>,
    /// Whether the 100th passer-by starts a line. The AmiGTA1 oracle has
    /// no Krishnas, so its runs turn this off.
    pub krishnas: bool,
    /// What each death the player is owed for since the last
    /// [`Peds::take_owed`] scores as: those his blast set alight, burnt
    /// to death.
    owed: Vec<u8>,
    /// Who killed each ped the script or a service named (serial non-zero).
    /// Outside the pool's wire format: `World::checkpoint` carries it as
    /// its own tail, so older checkpoints still load.
    #[serde(skip)]
    pub killers: std::collections::BTreeMap<u64, Killer>,
    /// The script's type for each ped `CHANGE_PED_TYPE` or a `PED`
    /// declaration gave one, by serial: what he does
    /// ([`Peds::change_type`]) and what killing him scores
    /// ([`Peds::kill_kind`]). Outside the wire format, as `killers` is:
    /// `World::checkpoint` carries it as its own tail.
    #[serde(skip)]
    pub script_types: std::collections::BTreeMap<u64, u8>,
    /// Moving goals of mission gunmen and pedestrians ordered to board
    /// a car, keyed by pedestrian serial ([`Peds::refresh_aims`]). Outside the wire
    /// format, as `script_types` is: `World::checkpoint` carries it as its
    /// own tail.
    #[serde(skip)]
    pub aims: std::collections::BTreeMap<u64, Aim>,
    /// Pavement blocks in view, memoised by camera block and view half-extents
    /// `(cbx, cby, hw, hh, count)`; derived from the map, so not saved.
    #[serde(skip)]
    pavement: (i32, i32, i32, i32, usize),
}

/// What a tick needs from the world.
pub struct TickCtx<'a> {
    pub map: &'a SimMap,
    pub cars: &'a [CarInfo],
    /// The view's centre: the player, or his car.
    pub cam: (i64, i64),
    /// Is the light green for traffic along x (or y)?
    pub green: &'a dyn Fn(bool) -> bool,
    /// The cars standing still, which passers-by turn at.
    pub standing: &'a [CarBody],
}

/// A standing car as passers-by meet it: its centre (16.16), heading and
/// half length and width in px.
#[derive(Debug, Clone, Copy)]
pub struct CarBody {
    pub x: i64,
    pub y: i64,
    pub layer: i32,
    pub face: i32,
    pub half_len: i64,
    pub half_wid: i64,
}

impl CarBody {
    /// Where `(x, y)` is from the car's centre, 16.16 px: along its length
    /// and across it.
    fn place(&self, x: i64, y: i64) -> (i64, i64) {
        let (s, c) = (i64::from(sin(self.face)), i64::from(cos(self.face)));
        let (dx, dy) = (x - self.x, y - self.y);
        ((dx * s - dy * c) >> 14, (dx * c + dy * s) >> 14)
    }

    /// How far inside the car, with [`CAR_MARGIN`] round it, 16.16 px;
    /// negative outside.
    fn depth(&self, x: i64, y: i64) -> i64 {
        let (along, across) = self.place(x, y);
        let long = ((self.half_len + CAR_MARGIN) << 16) - along.abs();
        let wide = ((self.half_wid + CAR_MARGIN) << 16) - across.abs();
        long.min(wide)
    }

    /// The side of the car nearest `(x, y)`: the heading straight out of it.
    fn side(&self, x: i64, y: i64) -> i32 {
        let (along, across) = self.place(x, y);
        let out = if along.abs() - (self.half_len << 16) > across.abs() - (self.half_wid << 16) {
            if along >= 0 { 0 } else { 128 }
        } else if across >= 0 {
            64
        } else {
            -64
        };
        (self.face + out) & 255
    }

    /// How far it is from `(x, y)` along the car's side on heading `way` to
    /// clear its corner, whole px.
    fn corner_distance(&self, x: i64, y: i64, way: i32) -> i64 {
        let (along, across) = self.place(x, y);
        let left = match (way - self.face) & 255 {
            0 => (self.half_len << 16) - along,
            128 => (self.half_len << 16) + along,
            64 => (self.half_wid << 16) - across,
            _ => (self.half_wid << 16) + across,
        };
        (left >> 16) + CAR_MARGIN + 1
    }
}

/// The car in the way of somebody stepping from `(x, y)` to `to`: one he
/// would be further inside of. So anybody caught in a car can walk out.
fn car_ahead(cars: &[CarBody], layer: i32, (x, y): (i64, i64), to: (i64, i64)) -> Option<&CarBody> {
    cars.iter().find(|c| {
        c.layer == layer && {
            let d = c.depth(to.0, to.1);
            d > 0 && d > c.depth(x, y)
        }
    })
}

/// The shorter turn from heading `a` to `b`, -128..128.
fn turn(a: i32, b: i32) -> i32 {
    ((b - a + 128) & 255) - 128
}

fn ground_at(map: &SimMap, x: i64, y: i64, z: i32) -> u8 {
    let (bx, by) = (x >> 21, y >> 21);
    if !(0..256).contains(&bx) || !(0..256).contains(&by) {
        return ground::BUILDING;
    }
    map.nav_ground(bx as i32, by as i32, z)
}

fn pavement_at(map: &SimMap, x: i64, y: i64, z: i32) -> bool {
    ground_at(map, x, y, z) == ground::PAVEMENT
}

/// Road, pavement or field: where a push may put him.
fn walkable(map: &SimMap, x: i64, y: i64, z: i32) -> bool {
    (ground::ROAD..=ground::FIELD).contains(&ground_at(map, x, y, z))
}

/// The point `px` world px along heading `a` from `(x, y)`.
fn ahead(x: i64, y: i64, a: i32, px: i64) -> (i64, i64) {
    (
        x + i64::from(sin(a)) * px * 4,
        y - i64::from(cos(a)) * px * 4,
    )
}

fn snap_cardinal(a: i32) -> i32 {
    ((a + 32) & 255) & !63
}

fn angle_to(fx: i64, fy: i64, tx: i64, ty: i64) -> i32 {
    (dir16((tx - fx) as i32, (ty - fy) as i32) >> 16) & 255
}

/// The traffic hint of the block under `(x, y)` on layer `z`; 1 is a light.
fn hint_at(map: &SimMap, x: i64, y: i64, z: i32) -> u8 {
    map.block((x >> 21) as i32, (y >> 21) as i32, z)
        .map_or(0, |b| b.traffic_hint())
}

/// A step `dist` px that way is not into a building, the air or water.
fn step_free(map: &SimMap, p: &Ped, ang: i32, dist: i64) -> bool {
    let (nx, ny) = ahead(p.x, p.y, ang, dist);
    !matches!(
        ground_at(map, nx, ny, p.layer),
        ground::BUILDING | ground::AIR | ground::WATER
    )
}

/// Where somebody being pulled out of a car stands in pull state `p.pull`.
fn pull_place(cars: &[CarInfo], p: &mut Ped) {
    let ci = &cars[p.pull_model];
    let s = p.pull.clamp(0, PULL_STATES - 1) as usize;
    let (fx, fy) = (i64::from(sin(p.pull_face)), -i64::from(cos(p.pull_face)));
    let (rx, ry) = (i64::from(cos(p.pull_face)), i64::from(sin(p.pull_face)));
    let along = ci.doors.first().map_or(0, |d| i64::from(d.rpy) / 2) + PULL_ALONG[s];
    let across = cars::door_side(ci) * (i64::from(ci.width >> 1) / 2 + PULL_LAT[s]);
    p.x = p.pull_cx + (fx * along + rx * across) * 4;
    p.y = p.pull_cy + (fy * along + ry * across) * 4;
}

impl Peds {
    /// A pool of `cap` slots, all empty.
    pub fn new(seed: u64, cap: usize) -> Self {
        Peds {
            p: vec![Ped::default(); cap],
            next_serial: 0,
            rng: if seed != 0 { seed } else { 1 },
            view_hw: 6,
            view_hh: 4,
            player_angle: 0,
            player_moving: false,
            gait_wheel: 0,
            spawn_edge: 0,
            spawn_dir: 0,
            remap_next: 0,
            fidget: false,
            spawned_since_retire: false,
            punch_wheel: 0,
            pl_x: 0,
            pl_y: 0,
            pl_layer: 0,
            pl_in_car: false,
            pl_door_x: 0,
            pl_door_y: 0,
            pl_slow: false,
            pl_hl: 0,
            pl_hw: 0,
            pl_face: 0,
            last: None,
            cross_rr: 0,
            cop_shoot: 0,
            cop_pulls_out: false,
            gang_aim: 0,
            gang_side: false,
            stats: PedStats::default(),
            cap,
            made: 0,
            leader: None,
            krishnas: true,
            owed: Vec::new(),
            killers: std::collections::BTreeMap::new(),
            script_types: std::collections::BTreeMap::new(),
            aims: std::collections::BTreeMap::new(),
            pavement: (i32::MIN, 0, 0, 0, 0),
        }
    }

    /// The crowd the view can carry: `cap`, held down to what the pavement in
    /// view supports in the game's view (AmiGTA1's fixed pool is left as is).
    fn view_cap(&mut self, map: &SimMap, cbx: i32, cby: i32) -> usize {
        if self.cap <= AMIGTA1_PEDS {
            return self.cap;
        }
        let key = (cbx, cby, self.view_hw, self.view_hh);
        if (
            self.pavement.0,
            self.pavement.1,
            self.pavement.2,
            self.pavement.3,
        ) != key
        {
            let mut n = 0;
            for by in (cby - key.3).max(1)..=(cby + key.3).min(254) {
                for bx in (cbx - key.2).max(1)..=(cbx + key.2).min(254) {
                    if map
                        .stand_layer(bx, by)
                        .is_some_and(|z| map.nav_ground(bx, by, z) == ground::PAVEMENT)
                    {
                        n += 1;
                    }
                }
            }
            self.pavement = (key.0, key.1, key.2, key.3, n);
        }
        self.cap
            .min(self.pavement.4 / PAVEMENT_PER_PED)
            .max(AMIGTA1_PEDS)
    }

    /// The side ped `i` is on, by the script's type he was given.
    pub fn side_of(&self, i: usize) -> Side {
        self.p
            .get(i)
            .filter(|p| p.serial != 0)
            .and_then(|p| self.script_types.get(&p.serial))
            .map_or(Side::Neutral, |&t| side(t))
    }

    /// Is a shot by `owner` (the player when `None`) one a friend fired?
    pub fn friend_shot(&self, owner: Option<usize>) -> bool {
        owner.is_some_and(|o| self.side_of(o) == Side::Friend)
    }

    /// Refresh each moving goal, taking the pedestrian position from
    /// the pool and the car from `car_at` (16.16 world px). A goal that is
    /// dead, written off or gone leaves him standing where he is, his gun
    /// down.
    pub fn refresh_aims(&mut self, car_at: &dyn Fn(u64) -> Option<(i64, i64)>) {
        let aims: Vec<(u64, Aim)> = self.aims.iter().map(|(&s, &a)| (s, a)).collect();
        for (serial, aim) in aims {
            let Some(i) = self.by_serial(serial) else {
                self.aims.remove(&serial);
                continue;
            };
            let at = match aim {
                Aim::Ped(t) => self.by_serial(t).and_then(|j| {
                    let q = &self.p[j];
                    (!q.corpse && q.shot == 0 && q.drown == 0).then_some((q.x, q.y))
                }),
                Aim::Car(c) => car_at(c),
            };
            let p = &mut self.p[i];
            match at {
                Some((x, y)) => {
                    p.tx = x;
                    p.ty = y;
                }
                None => {
                    self.aims.remove(&serial);
                    if matches!(p.mode, mode::HUNT | mode::SENDTO) {
                        p.mode = mode::MISSION;
                        p.speed = 0;
                        p.tx = 0;
                        p.ty = 0;
                    }
                }
            }
        }
    }

    /// What killing ped `i` scores as ([`ai_score_kind`]).
    pub fn kill_kind(&self, i: usize) -> u8 {
        self.p
            .get(i)
            .map_or(score::kind::CIVILIAN, |p| kill_kind(p, &self.script_types))
    }

    /// Ped `i` has just been dealt his death by `by` (`None`: nobody's
    /// doing). Only the named are kept, the latest cause winning.
    fn blame(&mut self, i: usize, by: Option<Killer>) {
        let Some(serial) = self.p.get(i).map(|p| p.serial).filter(|&s| s != 0) else {
            return;
        };
        match by {
            Some(k) => self.killers.insert(serial, k),
            None => self.killers.remove(&serial),
        };
    }

    /// The deaths the player is owed for since the last call, as score
    /// kinds, in turn: people his blast set alight who have burnt to death
    /// (`GTA8.EXE` pays them as burnt then, the owner's play, M6b).
    pub fn take_owed(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.owed)
    }

    /// The pool for a view: AmiGTA1's twelve at its fixed view, or `GAME_PEDS_REST`
    /// at [`SimView::GAME`], rising linearly with view area to `GAME_PEDS_MAX` at
    /// the widest zoom ([`ZOOM_MAX`]).
    pub fn cap_for(view: SimView) -> usize {
        let area = |v: SimView| (2 * v.half_w + 1) as usize * (2 * v.half_h + 1) as usize;
        if !view.follows {
            return (AMIGTA1_PEDS * area(view) / area(SimView::AMIGTA1)).max(AMIGTA1_PEDS);
        }
        // Spread rest..max across the whole zoom range, so the crowd keeps
        // growing to the widest camera instead of capping out early.
        let (rest, wide) = (area(SimView::GAME), area(SimView::GAME.at(ZOOM_MAX)));
        let grown =
            area(view).saturating_sub(rest) * (GAME_PEDS_MAX - GAME_PEDS_REST) / (wide - rest);
        (GAME_PEDS_REST + grown).clamp(AMIGTA1_PEDS, GAME_PEDS_MAX)
    }

    /// Current ambient crowd cap.
    pub fn cap(&self) -> usize {
        self.cap
    }

    /// Update the ambient crowd cap, growing the pool backing store if needed
    /// without shrinking past any existing slots.
    pub fn set_cap(&mut self, cap: usize) {
        self.cap = cap;
        if self.p.len() < cap {
            self.p.resize(cap, Ped::default());
        }
    }

    fn rand(&mut self) -> u64 {
        self.rng = self.rng.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (self.rng >> 16) & 0x7FFF
    }

    /// The view in blocks either side of its centre, and the player's
    /// heading and whether he is moving (the spawner's edge).
    pub fn set_view(&mut self, half_w: i32, half_h: i32, angle: i32, moving: bool) {
        self.view_hw = half_w;
        self.view_hh = half_h;
        self.player_angle = angle & 255;
        self.player_moving = moving;
    }

    /// Where the player is, for the police: in a car, its half extents
    /// and heading (px), and its driver's door.
    #[allow(clippy::too_many_arguments)]
    pub fn set_player(
        &mut self,
        x: i64,
        y: i64,
        layer: i32,
        car: Option<(i32, i32, i32)>,
        door: (i64, i64),
        slow: bool,
    ) {
        self.pl_x = x;
        self.pl_y = y;
        self.pl_layer = layer;
        self.pl_in_car = car.is_some();
        let (hl, hw, face) = car.unwrap_or((0, 0, 0));
        self.pl_hl = i64::from(hl);
        self.pl_hw = i64::from(hw);
        self.pl_face = face;
        self.pl_door_x = door.0;
        self.pl_door_y = door.1;
        self.pl_slow = slow && car.is_some();
    }

    /// Everybody on his feet, as obstacles for the fleet: alive and not
    /// lying down. AmiGTA1 lists the bodies too, and so do we.
    pub fn walkers(&self) -> impl Iterator<Item = (i64, i64, i32)> + '_ {
        self.p
            .iter()
            .filter(|p| p.alive && p.down == 0 && p.drown == 0)
            .map(|p| (p.x, p.y, p.layer))
    }

    /// How many are alive (bodies included).
    pub fn count(&self) -> usize {
        self.p.iter().filter(|p| p.alive).count()
    }

    fn reset(&mut self, i: usize, x: i64, y: i64, layer: i32, angle: i32, remap: i32) {
        let frame = (self.rand() & 7) as i32;
        let remap = if remap >= 0 {
            remap
        } else {
            let r = REMAPS[self.remap_next % REMAPS.len()];
            self.remap_next += 1;
            i32::from(r)
        };
        // What a slot keeps from its last occupant (the block clock, the
        // gunman's settings, the cop's clocks) it keeps, as AmiGTA1's does.
        let p = &mut self.p[i];
        p.x = x;
        p.y = y;
        p.layer = layer;
        p.angle = angle & 255;
        p.svc_q = 0;
        p.frame = frame;
        p.frame_tick = 0;
        p.remap = remap;
        p.alive = true;
        p.mission = false;
        p.hunt_pl = false;
        p.serial = 0;
        p.mode = mode::IDLE;
        p.sub = sub::WANDER;
        p.speed = 1;
        p.timer = 0;
        p.wobble = 0;
        p.tx = 0;
        p.ty = 0;
        p.gx = 0;
        p.gy = 0;
        p.stuck = 0;
        p.dodge = 0;
        p.dodge_side = 1;
        p.bent = 0;
        p.offscreen = 0;
        p.flee_aim = 0;
        p.down = 0;
        p.corpse = false;
        p.bled = false;
        p.pull = -1;
        p.pull_tick = 0;
        p.shot = 0;
        p.shot_step = 0;
        p.shot_tick = 0;
        p.shot_dir = 0;
        p.fall = 0;
        p.panic = 0;
        p.burn = 0;
        p.burn_frame = 0;
        p.burn_tick = 0;
        p.burn_owed = false;
        p.cop = false;
        p.uniform = false;
        p.weapon = 0;
        p.arrest = false;
        p.cop_cool = 0;
        p.shoot_req = false;
        p.shoot_angle = 0;
        p.execute = false;
        p.post = false;
        p.cross_axis_x = false;
        p.drown = 0;
        p.blood_steps = 0;
        p.blood_x = 0;
        p.blood_y = 0;
        p.line = line::NONE;
        p.ahead = -1;
        p.on_player = false;
        p.crumbs = [((x >> FP) as i32, (y >> FP) as i32); CRUMBS];
        p.crumb_at = 0;
    }

    /// An empty slot, or failing that the body out of sight longest that
    /// no ambulance is coming for.
    fn free_slot(&self) -> Option<usize> {
        if let Some(i) = self.p.iter().position(|p| !p.alive) {
            return Some(i);
        }
        let mut best = None;
        let mut off = 0;
        for (i, p) in self.p.iter().enumerate() {
            if p.corpse && !p.mission && p.svc_q != 2 && p.offscreen > off {
                best = Some(i);
                off = p.offscreen;
            }
        }
        best
    }

    /// A slot even if somebody has to give one up: the living ped out of
    /// sight longest goes, so somebody the player is watching can arrive.
    fn free_slot_forced(&self) -> Option<usize> {
        self.free_slot()
            .or_else(|| self.longest_out_of_sight(false))
    }

    /// A slot for a ped the script needs: as [`Self::free_slot_forced`],
    /// but with every passer-by in view one of them still goes, the first
    /// in the pool, as AmiGTA1's `gta_peds_spawn_mission` has it. A script
    /// takes its fail branch when its ped is not made, and the stock ones
    /// mostly end there: [1]'s `274 PED_ON 252 0 -1` (Jimmy) stopped the
    /// job, the taxi after him never parked, when the player had waited by
    /// the phone with the pool full of people on screen.
    fn free_slot_for_mission(&self) -> Option<usize> {
        self.free_slot().or_else(|| self.longest_out_of_sight(true))
    }

    /// The living passer-by out of sight longest (not a mission's, not in
    /// a line), or with `in_view_too` the first in view when nobody is out
    /// of sight.
    fn longest_out_of_sight(&self, in_view_too: bool) -> Option<usize> {
        let mut best = None;
        let mut off = if in_view_too { -1 } else { 0 };
        for (i, p) in self.p.iter().enumerate() {
            if p.alive && !p.mission && !p.in_line() && p.offscreen > off {
                best = Some(i);
                off = p.offscreen;
            }
        }
        best
    }

    /// One try at a birth on the edge of the view ahead of the player.
    fn spawn_one(&mut self, map: &SimMap, cbx: i32, cby: i32) -> bool {
        let Some(i) = self.free_slot() else {
            return false;
        };
        let (x0, x1) = (cbx - self.view_hw - 1, cbx + self.view_hw + 1);
        let (y0, y1) = (cby - self.view_hh - 1, cby + self.view_hh + 1);
        // The edge he is heading for, or each edge in turn when he stands.
        let edge = if self.player_moving {
            match self.player_angle {
                a if !(32..224).contains(&a) => 3,
                a if a < 96 => 1,
                a if a < 160 => 2,
                _ => 0,
            }
        } else {
            let e = self.spawn_edge;
            self.spawn_edge = (self.spawn_edge + 1) & 3;
            e
        };
        // Eight in ten walk into the view.
        self.spawn_dir = (self.spawn_dir + 1) % 10;
        let inward = self.spawn_dir < 8;
        let (bx, by, heading) = match edge {
            0 => {
                let by = y0 + (self.rand() % (y1 - y0 + 1) as u64) as i32;
                (x0, by, if inward { 64 } else { 192 })
            }
            1 => {
                let by = y0 + (self.rand() % (y1 - y0 + 1) as u64) as i32;
                (x1, by, if inward { 192 } else { 64 })
            }
            2 => {
                let bx = x0 + (self.rand() % (x1 - x0 + 1) as u64) as i32;
                (bx, y1, if inward { 0 } else { 128 })
            }
            _ => {
                let bx = x0 + (self.rand() % (x1 - x0 + 1) as u64) as i32;
                (bx, y0, if inward { 128 } else { 0 })
            }
        };
        if !(1..=254).contains(&bx) || !(1..=254).contains(&by) {
            return false;
        }
        let Some(layer) = map.stand_layer(bx, by) else {
            return false;
        };
        if map.nav_ground(bx, by, layer) != ground::PAVEMENT {
            return false;
        }
        let x = (i64::from(bx) * 32 + 4 + (self.rand() % 24) as i64) << 16;
        let y = (i64::from(by) * 32 + 4 + (self.rand() % 24) as i64) << 16;
        let taken = self.p.iter().enumerate().any(|(j, o)| {
            o.alive && j != i && o.layer == layer && {
                let (dx, dy) = ((o.x - x) >> 16, (o.y - y) >> 16);
                dx > -4 && dx < 4 && dy > -4 && dy < 4
            }
        });
        if taken {
            return false;
        }
        if self.cap > AMIGTA1_PEDS {
            let r = CROWD_RADIUS << 5;
            let near = self.p.iter().enumerate().filter(|(j, o)| {
                o.alive && !o.corpse && *j != i && o.layer == layer && {
                    let (dx, dy) = ((o.x - x) >> 16, (o.y - y) >> 16);
                    dx.abs() <= r && dy.abs() <= r
                }
            });
            if near.count() >= CROWD_LIMIT {
                return false;
            }
        }
        self.reset(i, x, y, layer, heading, -1);
        self.stats.spawned += 1;
        self.spawned_since_retire = true;
        // Every passer-by made counts, line or no line; the 100th starts
        // one. While a leader lives the count runs past 100.
        self.made += 1;
        if self.krishnas && self.made == KRISHNA_AT && self.leader.is_none() {
            self.make_line(i);
        }
        true
    }

    /// A Hare Krishna line at `(x, y)` (16.16) heading `angle`, as the
    /// 100th passer-by makes one: the leader in slot `i`'s place, or
    /// anywhere free. Returns the leader's slot, or `None` while a line
    /// lives or when there is no slot for him.
    pub fn spawn_line(&mut self, x: i64, y: i64, layer: i32, angle: i32) -> Option<usize> {
        if self.leader.is_some() {
            return None;
        }
        let i = self.free_slot_forced()?;
        self.reset(i, x, y, layer, angle, -1);
        Some(self.make_line(i))
    }

    /// Ped `i` becomes the leader, and six followers are made on his spot,
    /// each after the one made before him. Each takes an empty slot or an
    /// old body, or a new slot beyond the crowd's: nobody is let go for
    /// them.
    fn make_line(&mut self, i: usize) -> usize {
        let lp = self.p[i];
        let p = &mut self.p[i];
        p.line = line::LEADER;
        p.remap = KRISHNA_REMAP;
        self.leader = Some(i);
        let mut prev = i;
        for _ in 0..KRISHNA_FOLLOWERS {
            let j = match self.free_slot() {
                Some(j) => j,
                None => {
                    self.p.push(Ped::default());
                    self.p.len() - 1
                }
            };
            self.reset(j, lp.x, lp.y, lp.layer, lp.angle, KRISHNA_REMAP);
            let f = &mut self.p[j];
            f.line = line::FOLLOWER;
            f.ahead = prev as i32;
            f.mode = mode::FOLLOW;
            f.speed = 0;
            prev = j;
        }
        i
    }

    /// The driver of the car at `(cx, cy)` is dragged out of its door: put
    /// in the seat and walked through the six pull states against the car,
    /// then left lying beside it, then up and off. Takes the slot of
    /// somebody out of sight if it has to. `remap` -1 picks one.
    #[allow(clippy::too_many_arguments)]
    pub fn pull(
        &mut self,
        cars: &[CarInfo],
        cx: i64,
        cy: i64,
        face: i32,
        model: usize,
        layer: i32,
        remap: i32,
    ) -> Option<usize> {
        let i = self.free_slot_forced();
        self.last = i;
        let i = i?;
        let ci = &cars[model];
        let side = cars::door_side(ci) as i32;
        self.reset(i, cx, cy, layer, face + side * 64, remap);
        let p = &mut self.p[i];
        p.speed = 0;
        p.pull = 0;
        p.pull_tick = 0;
        p.pull_cx = cx;
        p.pull_cy = cy;
        p.pull_face = face & 255;
        p.pull_model = model;
        pull_place(cars, p);
        self.stats.spawned += 1;
        Some(i)
    }

    /// A bike's rider knocked off at `(x, y)` facing `angle`: the fall,
    /// lying, then up.
    pub fn knock_off(
        &mut self,
        x: i64,
        y: i64,
        layer: i32,
        angle: i32,
        remap: i32,
    ) -> Option<usize> {
        let i = self.free_slot_forced();
        self.last = i;
        let i = i?;
        self.reset(i, x, y, layer, angle, remap);
        let p = &mut self.p[i];
        p.fall = FALL_TICKS;
        p.speed = 0;
        p.tx = 0;
        p.ty = 0;
        self.stats.spawned += 1;
        Some(i)
    }

    /// Somebody put down at `(x, y)` facing `angle`, lying for `stun` ticks.
    /// Only into a free slot (or a body's).
    pub fn drop_ped(
        &mut self,
        x: i64,
        y: i64,
        layer: i32,
        angle: i32,
        remap: i32,
        stun: i32,
    ) -> bool {
        let Some(i) = self.free_slot() else {
            return false;
        };
        self.reset(i, x, y, layer, angle, remap);
        self.p[i].speed = 0;
        self.p[i].down = stun;
        self.stats.spawned += 1;
        true
    }

    /// Nobody about (tests that want an empty street).
    pub fn clear(&mut self) {
        for p in &mut self.p {
            p.alive = false;
        }
    }

    /// Killed where he stands, by `by`.
    pub fn kill(&mut self, i: usize, by: Option<Killer>) {
        let Some(p) = self.p.get_mut(i) else {
            return;
        };
        if !p.alive || p.corpse {
            return;
        }
        p.corpse = true;
        if p.cop {
            self.stats.cops_killed += 1;
        }
        // Killed some other way first: that way pays.
        p.burn = 0;
        p.burn_owed = false;
        p.speed = 0;
        p.down = 0;
        p.fall = 0;
        p.shot = 0;
        p.tx = 0;
        p.ty = 0;
        self.stats.killed += 1;
        self.blame(i, by);
    }

    /// The first ped a shot's box meets: the box runs `len_px` along
    /// `heading` from `(x, y)` and `hw_px` either side, each grown by a
    /// two-pixel body. Nearest along the line wins; `skip` is the shooter.
    /// Somebody already down, shot or being pulled out is not hit again.
    #[allow(clippy::too_many_arguments)]
    pub fn hit_segment(
        &self,
        x: i64,
        y: i64,
        heading: i32,
        len_px: i64,
        hw_px: i64,
        layer: i32,
        skip: Option<usize>,
        bullet: bool,
    ) -> Option<usize> {
        let (fx, fy) = (i64::from(sin(heading)), -i64::from(cos(heading)));
        let (rx, ry) = (i64::from(cos(heading)), i64::from(sin(heading)));
        // A bullet passes through the shooter's own side (Carnage3D's
        // `docs/ped.txt`): the enemy's through the enemy, the player's
        // and his friends' through his friends. Flames and blasts take
        // anybody.
        let mine = skip.map_or(Side::Friend, |o| self.side_of(o));
        let mut best: Option<(usize, i64)> = None;
        for (i, p) in self.p.iter().enumerate() {
            if !p.alive || p.corpse || p.pull >= 0 || p.shot != 0 || p.layer != layer {
                continue;
            }
            if skip == Some(i) {
                continue;
            }
            if let Some(owner) = skip
                && let Some(sh) = self.p.get(owner)
                && sh.cop
                && p.cop
            {
                continue;
            }
            if bullet && mine != Side::Neutral && self.side_of(i) == mine {
                continue;
            }
            let (dx, dy) = ((p.x - x) >> FP, (p.y - y) >> FP);
            if dx.abs() > 64 || dy.abs() > 64 {
                continue;
            }
            let along = (dx * fx + dy * fy) >> 14;
            let side = ((dx * rx + dy * ry) >> 14).abs();
            if along < -2 || along > len_px + 2 || side > hw_px + 2 {
                continue;
            }
            if best.is_none_or(|(_, b)| along < b) {
                best = Some((i, along));
            }
        }
        best.map(|(i, _)| i)
    }

    /// Ped `i` takes a bullet travelling along `heading`. Within a quarter
    /// turn of it he was shot in the back: he keeps the bullet's heading
    /// and falls forward. Otherwise he turns to face the shooter and falls
    /// back. Either way the body is carried along the bullet's line.
    pub fn shoot(&mut self, i: usize, heading: i32, by: Option<Killer>) {
        let Some(p) = self.p.get_mut(i) else {
            return;
        };
        if !p.alive || p.corpse || p.shot != 0 {
            return;
        }
        let d = (p.angle - heading) & 255;
        if !(64..=192).contains(&d) {
            p.shot = 2;
            p.angle = heading & 255;
        } else {
            p.shot = 1;
            p.angle = (heading + 128) & 255;
        }
        p.shot_dir = heading & 255;
        p.shot_step = 0;
        p.shot_tick = 0;
        // The shot pays for him, burning or not.
        p.burn_owed = false;
        p.speed = 0;
        p.down = 0;
        p.fall = 0;
        p.tx = 0;
        p.ty = 0;
        self.stats.shot += 1;
        self.blame(i, by);
    }

    /// A punch from `(x, y)` along `angle`: the original's 6×6-unit box
    /// 8 units ahead (3 px either way, 4 px ahead). The first ped standing
    /// in it is knocked down facing the puncher, except on the wheel's tenth
    /// step, when it turns and punches back.
    pub fn punch(&mut self, x: i64, y: i64, angle: i32, layer: i32) -> Punch {
        let (ax, ay) = ahead(x, y, angle, 4);
        let hit = self.p.iter().position(|p| {
            p.alive
                && !p.corpse
                && p.pull < 0
                && p.shot == 0
                && p.fall == 0
                && p.down == 0
                && p.layer == layer
                && ((p.x - ax) >> FP).abs() <= 3
                && ((p.y - ay) >> FP).abs() <= 3
        });
        let Some(i) = hit else {
            return Punch::Nobody;
        };
        // The wheel counts before it tests, as AmiGTA1's does: a first punch
        // is step 1, the tenth contact is the counter, then it starts again.
        self.punch_wheel = (self.punch_wheel + 1) % PUNCH_WHEEL;
        if self.punch_wheel >= PUNCH_LANDS {
            let p = &mut self.p[i];
            p.angle = (angle + 128) & 255;
            p.speed = 0;
            p.tx = 0;
            p.ty = 0;
            p.mode = mode::IDLE;
            p.panic = 0;
            return Punch::Counter(i);
        }
        let p = &mut self.p[i];
        p.angle = (angle + 128) & 255;
        p.fall = FALL_TICKS;
        p.speed = 0;
        p.tx = 0;
        p.ty = 0;
        p.mode = mode::IDLE;
        p.panic = 0;
        self.stats.punched += 1;
        Punch::Down(i)
    }

    /// A shot at `(x, y)` frightens everybody on their feet in its two-block
    /// cell and the eight around it (AmiGTA1 reads the original's cell
    /// list): they run straight away from it, at full speed, for a while.
    /// Returns the positions of the peds frightened on this call.
    pub fn panic(&mut self, x: i64, y: i64, layer: i32) -> Vec<(i32, i32, i32)> {
        let cell = |v: i64| v >> (FP + BLOCK_SHIFT + 1);
        let mut scared = Vec::new();
        for i in 0..self.p.len() {
            let p = &self.p[i];
            if !p.alive
                || p.corpse
                || p.pull >= 0
                || p.shot != 0
                || p.fall != 0
                || p.down != 0
                || p.layer != layer
                || p.speed >= 4
            {
                continue;
            }
            if (cell(p.x) - cell(x)).abs() > 1 || (cell(p.y) - cell(y)).abs() > 1 {
                continue;
            }
            let still = (p.x - x) >> FP == 0 && (p.y - y) >> FP == 0;
            let angle = if still {
                (self.rand() & 255) as i32
            } else {
                angle_to(x, y, p.x, p.y)
            };
            let p = &mut self.p[i];
            p.mode = mode::FLEE;
            p.gx = x;
            p.gy = y;
            p.flee_aim = 0;
            p.tx = 0;
            p.ty = 0;
            p.speed = 4;
            p.panic = PANIC_TICKS;
            p.angle = angle;
            scared.push((p.x as i32, p.y as i32, p.layer));
        }
        scared
    }

    /// Ped `i` is set alight by a fire at `(fx, fy)`: he runs from it and
    /// burns to death in [`BURN_TICKS`]. `owed`: the player's blast did
    /// it, and his death is paid then, as burnt ([`Peds::take_owed`]).
    /// `by` set him alight, and so killed him.
    pub fn burn(&mut self, i: usize, fx: i64, fy: i64, owed: bool, by: Option<Killer>) {
        let Some(p) = self.p.get_mut(i) else {
            return;
        };
        if !p.alive || p.corpse || p.shot != 0 || p.pull >= 0 || p.burn > 0 {
            return;
        }
        p.burn_owed = owed;
        p.burn = BURN_TICKS;
        p.burn_frame = 0;
        p.burn_tick = 0;
        p.mode = mode::FLEE;
        p.gx = fx;
        p.gy = fy;
        p.flee_aim = 0;
        p.panic = PANIC_TICKS;
        p.tx = 0;
        p.ty = 0;
        p.speed = 4;
        p.down = 0;
        p.fall = 0;
        if (p.x >> FP) != (fx >> FP) || (p.y >> FP) != (fy >> FP) {
            p.angle = angle_to(fx, fy, p.x, p.y);
        }
        self.blame(i, by);
    }

    /// The player's car against the crowd, centred at `(px, py)` facing
    /// `pface` with half extents in px. At `speed` [`RUN_OVER_SPEED`] or
    /// more a ped in the box is killed where he stands; slower, he is
    /// shoved along his own heading. Returns what
    /// each one killed standing scores as ([`Ped::score_kind`]), in turn.
    #[allow(clippy::too_many_arguments)]
    pub fn ram(
        &mut self,
        px: i64,
        py: i64,
        pface: i32,
        phl: i32,
        phw: i32,
        layer: i32,
        speed: i64,
    ) -> Vec<u8> {
        let (fx, fy) = (i64::from(sin(pface)), -i64::from(cos(pface)));
        let (rx, ry) = (i64::from(cos(pface)), i64::from(sin(pface)));
        let (phl, phw) = (i64::from(phl), i64::from(phw));
        let fast = speed.abs() >= RUN_OVER_SPEED;
        let mut hits = Vec::new();
        for p in &mut self.p {
            if !p.alive || p.corpse || p.pull >= 0 || p.layer != layer || p.drown > 0 {
                continue;
            }
            // A cop at his door holds the car.
            if p.pulling > 0 {
                continue;
            }
            let (dx, dy) = ((p.x - px) >> 16, (p.y - py) >> 16);
            if !(-64..=64).contains(&dx) || !(-64..=64).contains(&dy) {
                continue;
            }
            let along = ((dx * (fx >> 6) + dy * (fy >> 6)) >> 8).abs();
            let side = ((dx * (rx >> 6) + dy * (ry >> 6)) >> 8).abs();
            // A man lying flat has no 3 px of body and must be under the
            // car proper.
            if p.down > 0 && (along > phl - 2 || side > phw - 2) {
                continue;
            }
            if along > phl + 3 || side > phw + 3 {
                continue;
            }
            // Cerbera's ped.txt: PED_POLICE peds cannot slide over cars, so any
            // moving car squashes them instead of shoving them aside.
            if fast || (p.uniform && speed != 0) {
                p.corpse = true;
                p.burn_owed = false;
                if p.serial != 0 {
                    self.killers.insert(p.serial, Killer::Player);
                }
                if p.cop {
                    self.stats.cops_killed += 1;
                }
                if p.down == 0 {
                    p.speed = 0;
                    p.tx = 0;
                    p.ty = 0;
                    self.stats.killed += 1;
                    self.stats.runover += 1;
                    hits.push(kill_kind(p, &self.script_types));
                }
            } else if p.down == 0 {
                p.x += i64::from(sin(p.angle)) * 2;
                p.y -= i64::from(cos(p.angle)) * 2;
                p.speed = 0;
                p.timer = 3 * 3 / 2;
            }
        }
        hits
    }

    /// The gait wheel's pick, when a ped's gait runs out. No rest within
    /// sight of a corner.
    fn pick_gait(&mut self, p: &mut Ped, corner_ahead: bool) {
        let w = self.gait_wheel;
        let frames = |n: u64| (n * 3 / 2) as i32;
        if w <= 8 {
            p.sub = sub::WANDER;
            p.speed = 1;
            p.timer = frames(self.rand() % 400);
        } else if w <= 14 {
            p.sub = sub::BRISK;
            p.speed = 2;
            p.timer = frames(self.rand() % 200);
        } else if w == 15 {
            p.sub = sub::JOG;
            p.speed = 3;
            p.timer = frames(self.rand() % 200);
        } else if w <= 19 {
            if p.sub == sub::BLIP {
                p.sub = sub::WANDER;
                p.speed = 1;
                p.timer = frames(self.rand() % 400);
            } else {
                p.sub = sub::BLIP;
                p.speed = 1;
                p.timer = frames(self.rand() % 0x40);
            }
        } else if corner_ahead {
            p.sub = sub::WANDER;
            p.speed = 1;
            p.timer = frames(60);
        } else {
            p.sub = sub::STAND;
            p.speed = 0;
            p.timer = frames(self.rand() % 200);
        }
    }

    /// Up to 8 steps either way, never the same sign twice running.
    fn wobble(&mut self, p: &mut Ped) {
        let mut w = (self.rand() % 16) as i32 - 8;
        if (p.wobble < 0 && w < 0) || (p.wobble > 0 && w > 0) {
            w = -w;
        }
        p.wobble = w;
        p.angle = (p.angle + w) & 255;
    }

    /// The pavement ends ahead: aim at a spread point on the pavement to
    /// one side. False when there is none either side.
    fn corner(&mut self, map: &SimMap, p: &mut Ped) -> bool {
        let a = snap_cardinal(p.angle);
        let (lx, ly) = ahead(p.x, p.y, (a - 64) & 255, 32);
        let (rx, ry) = ahead(p.x, p.y, (a + 64) & 255, 32);
        let left = pavement_at(map, lx, ly, p.layer);
        let right = pavement_at(map, rx, ry, p.layer);
        if !left && !right {
            return false;
        }
        let side = if left && right {
            if self.rand() & 1 != 0 { -1 } else { 1 }
        } else if left {
            -1
        } else {
            1
        };
        let (sx, sy) = ahead(p.x, p.y, (a + side * 64) & 255, 32);
        let fwd = (self.rand() % 21) as i64;
        let lat = (self.rand() % 21) as i64 - 10;
        let (sx, sy) = ahead(sx, sy, a, fwd);
        let (sx, sy) = ahead(sx, sy, (a + 64) & 255, lat);
        p.tx = sx;
        p.ty = sy;
        p.angle = a;
        true
    }

    /// Somebody within 5 px ahead: lean away from him. True if anybody is.
    fn separation(&self, i: usize, p: &mut Ped) -> bool {
        let (fx, fy) = (i64::from(sin(p.angle)), -i64::from(cos(p.angle)));
        let mut crowded = false;
        for (k, o) in self.p.iter().enumerate() {
            if k == i || !o.alive || o.corpse || o.pull >= 0 || o.layer != p.layer {
                continue;
            }
            let (dx, dy) = ((o.x - p.x) >> 16, (o.y - p.y) >> 16);
            if !(-6..=6).contains(&dx) || !(-6..=6).contains(&dy) {
                continue;
            }
            let along = (dx * fx + dy * fy) >> 14;
            let side = (dx * fy - dy * fx) >> 14;
            if !(0..=5).contains(&along) {
                continue;
            }
            crowded = true;
            p.angle = (p.angle + if side >= 0 { -6 } else { 6 }) & 255;
        }
        crowded
    }

    fn shove(map: &SimMap, p: &mut Ped, px: i64, py: i64) {
        if walkable(map, p.x + px, p.y + py, p.layer) {
            p.x += px;
            p.y += py;
        } else if walkable(map, p.x + px, p.y, p.layer) {
            p.x += px;
        } else if walkable(map, p.x, p.y + py, p.layer) {
            p.y += py;
        }
    }

    /// Nobody stands inside anybody: every overlapping pair is pushed
    /// apart along the line between them, a pixel when deep, half when
    /// shallow, and slot order splits two on the same point.
    fn relax(&mut self, map: &SimMap) {
        let n = self.p.len();
        for a in 0..n {
            if !self.p[a].alive || self.p[a].corpse || self.p[a].pull >= 0 {
                continue;
            }
            for b in a + 1..n {
                let (pa, pb) = (self.p[a], self.p[b]);
                if !pb.alive || pb.corpse || pb.pull >= 0 || pb.layer != pa.layer {
                    continue;
                }
                let (dx, dy) = ((pb.x - pa.x) >> 16, (pb.y - pa.y) >> 16);
                if !(-APART_PX..=APART_PX).contains(&dx) || !(-APART_PX..=APART_PX).contains(&dy) {
                    continue;
                }
                let d2 = dx * dx + dy * dy;
                if d2 >= APART_PX * APART_PX {
                    continue;
                }
                let step: i64 = if d2 <= 4 { 1 << 16 } else { 1 << 15 };
                let (px, py) = if dx == 0 && dy == 0 {
                    (step, 0)
                } else {
                    let big = dx.abs().max(dy.abs());
                    (step * dx / big, step * dy / big)
                };
                Self::shove(map, &mut self.p[b], px, py);
                Self::shove(map, &mut self.p[a], -px, -py);
            }
        }
    }

    /// The block clock behind the walk-away rule: how long a ped who
    /// wants to move has been in the same block.
    fn block_clock(p: &mut Ped) {
        let (bx, by) = ((p.x >> 21) as i32, (p.y >> 21) as i32);
        if !p.alive || p.corpse || p.pull >= 0 || p.down > 0 || p.fall > 0 {
            p.blk_ticks = 0;
            p.blk_x = bx;
            p.blk_y = by;
            return;
        }
        if bx != p.blk_x || by != p.blk_y {
            p.blk_x = bx;
            p.blk_y = by;
            p.blk_ticks = 0;
            return;
        }
        if p.speed > 0 {
            p.blk_ticks += 1;
        }
    }

    /// How far a cop is from the player: to the nearest bodywork when he is
    /// in a car, and whether the cop is under it.
    fn dist_to_player(&self, p: &Ped) -> (i64, bool) {
        let (dx, dy) = ((self.pl_x - p.x) >> 16, (self.pl_y - p.y) >> 16);
        if !self.pl_in_car {
            return (dx.abs().max(dy.abs()), false);
        }
        let (fx, fy) = (i64::from(sin(self.pl_face)), -i64::from(cos(self.pl_face)));
        let (rx, ry) = (i64::from(cos(self.pl_face)), i64::from(sin(self.pl_face)));
        let along = ((dx * (fx >> 6) + dy * (fy >> 6)) >> 8).abs();
        let side = ((dx * (rx >> 6) + dy * (ry >> 6)) >> 8).abs();
        let inside = along < self.pl_hl && side < self.pl_hw;
        let along = (along - self.pl_hl).max(0);
        let side = (side - self.pl_hw).max(0);
        (along.max(side), inside)
    }

    /// One tick for everybody: the pulls, the bodies, the brains, then the
    /// spawner and the push apart.
    pub fn tick(&mut self, ctx: &TickCtx, say: &mut dyn FnMut(String)) {
        let (cbx, cby) = ((ctx.cam.0 >> 21) as i32, (ctx.cam.1 >> 21) as i32);
        self.line_tick(say);
        self.retire_far_line(cbx, cby);
        let mut living_crowd = 0;
        let (hw, hh) = (self.view_hw, self.view_hh);
        let far_x = (hw + 12).max(24);
        let far_y = (hh + 12).max(24);
        for i in 0..self.p.len() {
            if !self.p[i].alive {
                continue;
            }
            let mut p = self.p[i];
            let (bx, by) = ((p.x >> 21) as i32, (p.y >> 21) as i32);
            let in_view = bx >= cbx - hw - 2
                && bx <= cbx + hw + 2
                && by >= cby - hh - 2
                && by <= cby + hh + 2;
            if in_view {
                p.offscreen = 0;
            } else {
                p.offscreen += 1;
                let far =
                    bx < cbx - far_x || bx > cbx + far_x || by < cby - far_y || by > cby + far_y;
                // A living line member stays while near the player; retire_far_line handles far lines.
                if !p.mission
                    && !p.in_line()
                    && ((p.corpse && p.offscreen > CORPSE_TICKS)
                        || (!p.corpse && p.pull < 0 && p.offscreen > RETIRE_TICKS)
                        || far)
                {
                    p.alive = false;
                    self.spawned_since_retire = false;
                    self.p[i] = p;
                    continue;
                }
            }
            if !p.corpse && !p.mission {
                living_crowd += 1;
            }
            self.gait_wheel = self.gait_wheel % 20 + 1;
            let p = self.think(i, p, ctx, say);
            self.p[i] = p;
        }
        self.line_tick(say);
        let had_line = self.leader.is_some();
        let cap = self.view_cap(ctx.map, cbx, cby);
        if living_crowd < cap {
            let tries = if self.cap > AMIGTA1_PEDS {
                SPAWN_TRIES
            } else if !self.spawned_since_retire {
                2
            } else {
                1
            };
            for _ in 0..tries {
                if self.spawn_one(ctx.map, cbx, cby) {
                    break;
                }
            }
        }
        if let Some(l) = self.leader.filter(|_| !had_line) {
            let p = &self.p[l];
            say(format!(
                "ped: a Hare Krishna line, leader {l} at ({},{}), passer-by {}",
                p.x >> 21,
                p.y >> 21,
                self.made
            ));
        }
        self.relax(ctx.map);
    }

    /// Retire the whole Hare Krishna line cleanly once its leader is far beyond
    /// the view and every member is off-screen, freeing its slots and allowing a
    /// new line later without triggering leader-death scatter.
    fn retire_far_line(&mut self, cbx: i32, cby: i32) {
        let Some(l) = self.leader else {
            return;
        };
        let lp = self.p[l];
        if !lp.in_line() || lp.line != line::LEADER {
            return;
        }
        let (lbx, lby) = ((lp.x >> 21) as i32, (lp.y >> 21) as i32);
        let (rx, ry) = (
            self.view_hw + KRISHNA_RETIRE_MARGIN,
            self.view_hh + KRISHNA_RETIRE_MARGIN,
        );
        if (lbx - cbx).abs() <= rx && (lby - cby).abs() <= ry {
            return;
        }
        let all_offscreen = self.p.iter().all(|p| {
            if !p.in_line() {
                return true;
            }
            let (bx, by) = ((p.x >> 21) as i32, (p.y >> 21) as i32);
            (bx - cbx).abs() > self.view_hw + 2 || (by - cby).abs() > self.view_hh + 2
        });
        if !all_offscreen {
            return;
        }
        for p in &mut self.p {
            if p.in_line() {
                p.alive = false;
                p.line = line::NONE;
                p.ahead = -1;
            }
        }
        self.leader = None;
        self.made = 0;
        self.spawned_since_retire = false;
    }

    /// The line after its deaths. With the leader dead, the rest scatter
    /// from where he fell (the original's type 42, mode 1) and the count
    /// starts again. Otherwise each follower whose man in front has died
    /// follows the next one up.
    fn line_tick(&mut self, say: &mut dyn FnMut(String)) {
        let Some(l) = self.leader else {
            return;
        };
        let lp = self.p[l];
        if !lp.in_line() || lp.line != line::LEADER {
            for p in &mut self.p {
                if p.line != line::FOLLOWER {
                    continue;
                }
                p.ahead = -1;
                if !p.alive || p.corpse {
                    p.line = line::NONE;
                    continue;
                }
                p.line = line::LEADERLESS;
                p.mode = mode::FLEE;
                p.gx = lp.x;
                p.gy = lp.y;
                p.flee_aim = 0;
                p.panic = PANIC_TICKS;
                p.speed = 4;
                p.tx = 0;
                p.ty = 0;
                if (p.x >> FP) != (lp.x >> FP) || (p.y >> FP) != (lp.y >> FP) {
                    p.angle = angle_to(lp.x, lp.y, p.x, p.y);
                }
            }
            if self.p[l].line == line::LEADER {
                self.p[l].line = line::NONE;
            }
            self.leader = None;
            self.made = 0;
            say(format!(
                "ped: Krishna leader {l} is dead - the line scatters"
            ));
            return;
        }
        for j in 0..self.p.len() {
            if !self.p[j].in_line() || self.p[j].line != line::FOLLOWER {
                continue;
            }
            let mut a = self.p[j].ahead;
            for _ in 0..=KRISHNA_FOLLOWERS {
                match usize::try_from(a).ok().and_then(|k| self.p.get(k)) {
                    Some(q) if q.in_line() => break,
                    Some(q) if q.line == line::FOLLOWER => a = q.ahead,
                    _ => {
                        a = l as i32;
                        break;
                    }
                }
            }
            self.p[j].ahead = a;
        }
        for p in &mut self.p {
            if p.line == line::FOLLOWER && !p.in_line() {
                p.line = line::NONE;
            }
        }
    }

    /// The leader's look round: checks whether the nearest person within
    /// half a block of him is the player on foot.
    fn leader_sees_player(&self, i: usize, p: &Ped) -> bool {
        if self.pl_in_car || self.pl_layer != p.layer {
            return false;
        }
        let d = ((self.pl_x - p.x) >> FP)
            .abs()
            .max(((self.pl_y - p.y) >> FP).abs());
        if d > LEADER_SEES_PX {
            return false;
        }
        !self.p.iter().enumerate().any(|(k, o)| {
            k != i
                && o.alive
                && !o.corpse
                && o.layer == p.layer
                && ((o.x - p.x) >> FP).abs().max(((o.y - p.y) >> FP).abs()) < d
        })
    }

    /// A follower's aim and pace: along the trail of the one in front (or
    /// at the player, for a leader after him), a gap behind, and faster
    /// when he falls back.
    fn follow(&self, p: &mut Ped) {
        p.mode = mode::FOLLOW;
        p.tx = 0;
        p.ty = 0;
        let (gx, gy, pace, trail) = if p.on_player {
            (self.pl_x >> FP, self.pl_y >> FP, 1, None)
        } else {
            let Some(a) = usize::try_from(p.ahead)
                .ok()
                .and_then(|k| self.p.get(k))
                .filter(|a| a.alive || !p.mission)
            else {
                p.speed = 0;
                return;
            };
            (a.x >> FP, a.y >> FP, a.speed, Some((a.crumbs, a.crumb_at)))
        };
        let (px, py) = (p.x >> FP, p.y >> FP);
        let cheb = |x: i64, y: i64, tx: i64, ty: i64| (tx - x).abs().max((ty - y).abs());
        let d = cheb(px, py, gx, gy);
        if d <= FOLLOW_GAP_PX {
            p.speed = 0;
            return;
        }
        // The oldest point of his trail still nearer him than we are.
        let mut aim = (gx, gy);
        if let Some((crumbs, at)) = trail {
            for k in 0..CRUMBS {
                let (cx, cy) = crumbs[(usize::from(at) + k) % CRUMBS];
                let (cx, cy) = (i64::from(cx), i64::from(cy));
                if cheb(cx, cy, gx, gy) < d && cheb(px, py, cx, cy) >= 2 {
                    aim = (cx, cy);
                    break;
                }
            }
        }
        p.angle = angle_to(px << FP, py << FP, aim.0 << FP, aim.1 << FP);
        p.speed = if d > 3 * FOLLOW_GAP_PX {
            4
        } else if d > FOLLOW_GAP_PX + 6 {
            (pace + 1).clamp(2, 4)
        } else {
            pace.clamp(1, 4)
        };
    }

    /// One ped's tick after the view check.
    fn think(&mut self, i: usize, mut p: Ped, ctx: &TickCtx, say: &mut dyn FnMut(String)) -> Ped {
        let map = ctx.map;
        // Last tick's sidestep bend: off again below, once he is on his
        // feet; a tick spent down, pulled or burning keeps the heading.
        let bent = std::mem::take(&mut p.bent);
        if p.pull >= 0 {
            p.pull_tick += 1;
            if p.pull_tick >= PULL_TICKS {
                p.pull_tick = 0;
                p.pull += 1;
                if p.pull == 2 {
                    p.angle = p.pull_face;
                }
                if p.pull >= PULL_STATES {
                    let side = cars::door_side(&ctx.cars[p.pull_model]) as i32;
                    p.pull = -1;
                    p.down = PULL_DOWN_TICKS;
                    p.angle = (p.pull_face + side * 64) & 255;
                    return p;
                }
            }
            pull_place(ctx.cars, &mut p);
            return p;
        }
        if p.corpse {
            return p;
        }
        if p.drown > 0 {
            // Gone under: nothing more to do but last.
            p.drown += 1;
            if p.drown > DROWN_TICKS {
                p.alive = false;
                self.stats.drowned += 1;
                self.stats.killed += 1;
                say(format!("ped: {i} drowned"));
            }
            return p;
        }
        // The script's own stands where he was put, but not on the water:
        // GTA8.EXE's `PED` put in it was gone within a second
        // (`ped_decls.probe`).
        if p.mode == mode::MISSION
            && p.burn <= 0
            && p.down == 0
            && ground_at(map, p.x, p.y, p.layer) != ground::WATER
        {
            p.speed = 0;
            return p;
        }
        if p.burn > 0 {
            p.burn_tick += 1;
            if p.burn_tick >= FIRE_FRAME_TICKS {
                p.burn_tick = 0;
                p.burn_frame = (p.burn_frame + 1) % FIRE_FRAMES;
            }
            p.burn -= 1;
            if p.burn == 0 {
                if std::mem::take(&mut p.burn_owed) {
                    self.owed.push(kill_kind(&p, &self.script_types));
                }
                p.corpse = true;
                p.bled = true;
                if p.cop {
                    self.stats.cops_killed += 1;
                }
                p.speed = 0;
                p.tx = 0;
                p.ty = 0;
                self.stats.killed += 1;
                return p;
            }
            if p.down == 0 && p.fall == 0 && p.pull < 0 {
                p.speed = 4;
            }
        }
        if p.shot != 0 {
            // Carried along the bullet's line for three states (a wall
            // stops it), then a body.
            if p.shot_step < SHOT_STATES - 1 {
                let nx = p.x + i64::from(sin(p.shot_dir)) * 3;
                let ny = p.y - i64::from(cos(p.shot_dir)) * 3;
                if ground_at(map, nx, ny, p.layer) != ground::BUILDING {
                    p.x = nx;
                    p.y = ny;
                }
            }
            p.shot_tick += 1;
            if p.shot_tick >= SHOT_STATE_TICKS {
                p.shot_tick = 0;
                p.shot_step += 1;
                if p.shot_step >= SHOT_STATES {
                    p.corpse = true;
                    if p.cop {
                        self.stats.cops_killed += 1;
                    }
                    p.speed = 0;
                    p.down = 0;
                    p.tx = 0;
                    p.ty = 0;
                    self.stats.killed += 1;
                }
            }
            return p;
        }
        if p.fall > 0 {
            // Knocked back half a px a tick (away from his heading: he
            // faces whoever hit him), then lying.
            let nx = p.x - i64::from(sin(p.angle)) * 2;
            let ny = p.y + i64::from(cos(p.angle)) * 2;
            if ground_at(map, nx, ny, p.layer) != ground::BUILDING {
                p.x = nx;
                p.y = ny;
            }
            p.fall -= 1;
            if p.fall == 0 {
                p.down = PUNCH_DOWN_TICKS;
            }
            return p;
        }
        if ground_at(map, p.x, p.y, p.layer) == ground::WATER {
            // In the water: he goes under (ours; AmiGTA1's stand on it).
            p.drown = 1;
            p.speed = 0;
            p.down = 0;
            p.tx = 0;
            p.ty = 0;
            say(format!(
                "ped: {i} in the water at ({},{})",
                p.x >> 21,
                p.y >> 21
            ));
            return p;
        }
        if p.panic > 0 {
            p.panic -= 1;
        }
        if p.down > 0 {
            // Up when the count runs out, a quarter turn round.
            p.down -= 1;
            if p.down == 0 {
                p.angle = (p.angle + 64) & 255;
                p.mode = mode::IDLE;
                p.sub = sub::WANDER;
                p.speed = 1;
                p.timer = 0;
            }
            return p;
        }

        // Back to the heading the sidestep bent, so a mode that keeps his
        // heading from tick to tick sees his own and not the bent one.
        p.angle = (p.angle - bent) & 255;
        let here = ground_at(map, p.x, p.y, p.layer);
        // The Hare Krishnas: the leader may take up after the player; a
        // follower, or the leader after him, keeps to the one ahead.
        if p.line == line::LEADER {
            if p.on_player && self.pl_in_car {
                p.on_player = false;
                p.mode = mode::IDLE;
                p.sub = sub::WANDER;
                p.speed = 1;
                p.timer = 0;
                say(format!("ped: Krishna leader {i} lets the player go"));
            } else if !p.on_player && p.burn <= 0 && self.leader_sees_player(i, &p) {
                p.on_player = true;
                say(format!("ped: Krishna leader {i} follows the player"));
            }
        }
        // And a ped the script told to keep behind another.
        let follows = p.mission && p.mode == mode::FOLLOW && p.ahead >= 0;
        if (p.line == line::FOLLOWER || p.on_player || follows) && p.burn <= 0 {
            self.follow(&mut p);
            if p.speed > 0 {
                self.step(&mut p, here, map, i, say);
            }
            p.drop_crumb();
            Self::block_clock(&mut p);
            Self::cadence(&mut p);
            return p;
        }
        if p.cop {
            if !self.cop_brain(&mut p, say) {
                return p;
            }
            if !self.pl_in_car
                && p.speed > 0
                && p.layer == self.pl_layer
                && let Some((x, y)) = crate::traffic::pursuit::walk::waypoint(
                    map,
                    p.layer,
                    (p.x, p.y),
                    (self.pl_x, self.pl_y),
                )
                && (x, y) != (self.pl_x, self.pl_y)
            {
                p.angle = angle_to(p.x, p.y, x, y);
            }
        } else if p.mode == mode::HUNT || p.mode == mode::SENDTO {
            self.script_brain(i, &mut p, map, say);
        } else if p.mode == mode::CROSS {
            let (dx, dy) = ((p.tx - p.x) >> 16, (p.ty - p.y) >> 16);
            let d = dx.abs().max(dy.abs());
            if p.sub == sub::STAND {
                if (ctx.green)(p.cross_axis_x) {
                    p.sub = sub::JOG;
                    p.speed = 4;
                    self.stats.crossings += 1;
                    say(format!(
                        "ped: {i} sets off across at ({},{}) to ({},{})",
                        p.x >> 16,
                        p.y >> 16,
                        p.tx >> 16,
                        p.ty >> 16
                    ));
                }
            } else {
                p.angle = angle_to(p.x, p.y, p.tx, p.ty);
                p.speed = if d > 6 { 4 } else { 2 };
                if d <= 4 {
                    p.mode = mode::IDLE;
                    p.sub = sub::WANDER;
                    p.speed = 1;
                    p.timer = 0;
                    p.tx = 0;
                    p.ty = 0;
                    p.angle = snap_cardinal(p.angle);
                    self.stats.crossed += 1;
                    say(format!("ped: {i} crossed"));
                }
            }
        } else if here == ground::ROAD && p.mode != mode::FLEE {
            // On the road: run from where he stepped on.
            p.mode = mode::FLEE;
            p.gx = p.x;
            p.gy = p.y;
            p.flee_aim = 0;
            p.tx = 0;
            p.ty = 0;
        }
        if p.mode == mode::FLEE {
            let for_good = p.mission && self.script_types.get(&p.serial) == Some(&TYPE_FLEE);
            if for_good && p.hunt_pl {
                p.gx = self.pl_x;
                p.gy = self.pl_y;
            }
            let (dgx, dgy) = ((p.x - p.gx) >> 16, (p.y - p.gy) >> 16);
            if !for_good
                && here == ground::PAVEMENT
                && p.panic == 0
                && (!(-32..=32).contains(&dgx) || !(-32..=32).contains(&dgy))
            {
                p.mode = mode::IDLE;
                p.sub = sub::WANDER;
                p.speed = 1;
                p.timer = 0;
                p.angle = snap_cardinal(p.angle);
            } else {
                p.speed = 4;
                p.flee_aim += 1;
                if p.flee_aim >= 5 * 3 / 2 {
                    p.flee_aim = 0;
                    if dgx != 0 || dgy != 0 {
                        p.angle = angle_to(p.gx, p.gy, p.x, p.y);
                    }
                }
            }
        }

        // A lit crossing: one tick in eleven, an idle ped on a light block
        // tries the next of the four ways round. The next block that way
        // must be a light on the road, with pavement within eight blocks.
        if p.mode == mode::IDLE
            && p.tx == 0
            && p.down == 0
            && self.rand().is_multiple_of(11)
            && hint_at(map, p.x, p.y, p.layer) == 1
        {
            const SX: [i32; 4] = [0, 1, 0, -1];
            const SY: [i32; 4] = [-1, 0, 1, 0];
            let d = (self.cross_rr & 3) as usize;
            let (bx, by) = ((p.x >> 21) as i32, (p.y >> 21) as i32);
            self.cross_rr = (self.cross_rr + 1) & 3;
            let at = |k: i32| {
                (
                    i64::from(bx + SX[d] * k) << 21,
                    i64::from(by + SY[d] * k) << 21,
                )
            };
            let (nx, ny) = at(1);
            if hint_at(map, nx, ny, p.layer) == 1 && ground_at(map, nx, ny, p.layer) == ground::ROAD
            {
                let mut found = 0;
                for k in 2..=8 {
                    let (kx, ky) = at(k);
                    let g = ground_at(map, kx, ky, p.layer);
                    if g == ground::PAVEMENT {
                        found = k;
                        break;
                    } else if g != ground::ROAD {
                        break;
                    }
                }
                if found != 0 {
                    p.mode = mode::CROSS;
                    p.sub = sub::STAND;
                    p.speed = 0;
                    p.cross_axis_x = SX[d] != 0;
                    p.tx = (i64::from(bx + SX[d] * found) * 32 + 16) << 16;
                    p.ty = (i64::from(by + SY[d] * found) * 32 + 16) << 16;
                    p.angle = (d as i32 * 64) & 255;
                }
            }
        }

        if p.mode == mode::IDLE {
            let (ax, ay) = ahead(p.x, p.y, snap_cardinal(p.angle), 24);
            let corner_ahead = !pavement_at(map, ax, ay, p.layer);
            if p.tx == 0 {
                p.timer -= 1;
                if p.timer <= 0 {
                    self.pick_gait(&mut p, corner_ahead);
                }
                if p.sub == sub::STAND {
                    // Shifting on his feet, through a flag they all share.
                    if !self.fidget {
                        let r = self.rand();
                        if r < 6000 {
                            self.fidget = true;
                            p.angle = (p.angle - 8) & 255;
                        } else if r > 26000 {
                            self.fidget = true;
                            p.angle = (p.angle + 8) & 255;
                        }
                    } else if self.rand() < 16000 {
                        self.fidget = false;
                    }
                } else if p.sub == sub::VEER_L || p.sub == sub::VEER_R {
                    // Four frames back towards the pavement, then straight.
                    if p.timer <= 100 * 3 / 2 - 4 * 3 / 2 {
                        p.angle = snap_cardinal(p.angle);
                        p.sub = sub::WANDER;
                        p.speed = 1;
                    }
                } else {
                    if p.sub == sub::BLIP || self.rand() > 24000 {
                        self.wobble(&mut p);
                    }
                    if corner_ahead {
                        // Nowhere to the side either: carry on, and let the
                        // step decide.
                        self.corner(map, &mut p);
                    } else if p.angle & 63 != 0 {
                        // Drifting at a slant: pavement's edge 6 px to a side
                        // turns him 45 degrees back.
                        let (qx, qy) = ahead(p.x, p.y, (p.angle - 64) & 255, 6);
                        if !pavement_at(map, qx, qy, p.layer) {
                            p.sub = sub::VEER_R;
                            p.angle = (p.angle + 32) & 255;
                            p.timer = 100 * 3 / 2;
                        } else {
                            let (qx, qy) = ahead(p.x, p.y, (p.angle + 64) & 255, 6);
                            if !pavement_at(map, qx, qy, p.layer) {
                                p.sub = sub::VEER_L;
                                p.angle = (p.angle - 32) & 255;
                                p.timer = 100 * 3 / 2;
                            }
                        }
                    }
                }
            } else {
                // To the corner target; within 9 px it is reached.
                let (dx, dy) = ((p.tx - p.x) >> 16, (p.ty - p.y) >> 16);
                if dx > -9 && dx < 9 && dy > -9 && dy < 9 {
                    p.tx = 0;
                    p.ty = 0;
                    p.angle = snap_cardinal(p.angle);
                } else {
                    p.angle = angle_to(p.x, p.y, p.tx, p.ty);
                }
                if p.speed == 0 {
                    p.speed = 1;
                }
            }
        }

        // Keeping apart, before the step: a shuffle and a sidestep, never a
        // stop.
        let crowded = self.separation(i, &mut p);
        if crowded && p.speed > 1 && p.mode == mode::IDLE {
            p.speed = 1;
        }
        let free_to_dodge = crowded && p.dodge == 0 && p.speed > 0 && p.pull < 0 && !p.arrest;
        if free_to_dodge
            && p.blk_ticks > LEAVE_TICKS
            && p.mode == mode::IDLE
            && p.tx == 0
            && p.ty == 0
        {
            // Stuck in a crowd for two seconds with nowhere to be: turn
            // his back on the nearest body and walk off.
            let mut best = None;
            let mut bd = 0;
            for (k, o) in self.p.iter().enumerate() {
                if k == i || !o.alive || o.corpse || o.layer != p.layer {
                    continue;
                }
                let (ddx, ddy) = ((o.x - p.x) >> 16, (o.y - p.y) >> 16);
                let d = ddx * ddx + ddy * ddy;
                if best.is_none() || d < bd {
                    best = Some(k);
                    bd = d;
                }
            }
            if let Some(b) = best {
                const TURN: [i32; 4] = [0, 64, -64, 128];
                let o = self.p[b];
                let away = snap_cardinal(angle_to(o.x, o.y, p.x, p.y));
                for t in TURN {
                    if step_free(map, &p, (away + t) & 255, 12) {
                        p.angle = (away + t) & 255;
                        p.dodge = DODGE_TICKS * 2;
                        p.dodge_side = 0;
                        break;
                    }
                }
            }
        }
        if crowded && p.dodge == 0 && p.speed > 0 && p.pull < 0 && !p.arrest {
            if step_free(map, &p, (p.angle + DODGE_TURN) & 255, 8) {
                p.dodge = DODGE_TICKS;
                p.dodge_side = 1;
            } else if step_free(map, &p, (p.angle - DODGE_TURN) & 255, 8) {
                p.dodge = DODGE_TICKS;
                p.dodge_side = -1;
            }
        }
        if p.rounding() {
            p.dodge -= 1;
        } else if p.dodge > 0 {
            let a = (p.angle + DODGE_TURN * p.dodge_side) & 255;
            p.dodge -= 1;
            if p.dodge_side != 0 && p.speed > 0 {
                if step_free(map, &p, a, 8) {
                    p.angle = a;
                    p.bent = DODGE_TURN * p.dodge_side;
                } else {
                    // Walled on that side: his own heading for the rest of
                    // the sidestep (ours: AmiGTA1 tries the side again
                    // next tick, and a man along a kerb turned a quarter
                    // and back on alternate ticks).
                    p.dodge_side = 0;
                }
            }
            if p.speed == 1 {
                p.speed = 2;
            }
        }

        // The police and the script's people have car doors to get to.
        if !p.cop && !p.mission {
            self.round_car(&mut p, map, ctx.standing);
        }
        if p.speed > 0 {
            self.step(&mut p, here, map, i, say);
        }
        // The line, and anybody the script typed: a `PED 5` may follow him.
        if p.line != line::NONE || self.script_types.contains_key(&p.serial) {
            p.drop_crumb();
        }
        Self::block_clock(&mut p);
        Self::cadence(&mut p);
        p
    }

    /// A standing car in his way: he walks up to it and turns along its side,
    /// as at a wall, and goes where his new heading takes him. Off the end of
    /// the car the pavement's edge turns him on or back ([`Self::corner`]),
    /// and a narrow pavement leads him over the road. Measured
    /// (`docs/M6B_PROBES.md`, peds and parked cars): he turns towards
    /// pavement sooner than road, and never to a wall. (AmiGTA1's people walk
    /// through cars.)
    fn round_car(&mut self, p: &mut Ped, map: &SimMap, cars: &[CarBody]) {
        let (x, y, layer) = (p.x, p.y, p.layer);
        // A car has stopped on top of him, or he got up beside one.
        if let Some(c) = cars
            .iter()
            .find(|c| c.layer == layer && c.depth(x, y) > 1 << 16)
        {
            let (ox, oy) = ahead(0, 0, c.side(x, y), 1);
            Self::shove(map, p, ox, oy);
        }
        if p.speed == 0 {
            return;
        }
        let Some(car) = car_ahead(cars, layer, (x, y), ahead(x, y, p.angle, CAR_LOOK)) else {
            return;
        };
        let side = car.side(x, y);
        let heading = |way: i32| (side + way.signum() * 64) & 255;
        // How far that way the road is, 0 when it is pavement as far as he
        // looks for a corner; none when he can't go.
        let strolling = p.mode == mode::IDLE && pavement_at(map, x, y, layer);
        let leads = |way: i32| {
            let w = heading(way);
            let at = |px: i64| ahead(x, y, w, px);
            let (sx, sy) = at(CAR_LOOK);
            if !walkable(map, sx, sy, layer) || car_ahead(cars, layer, (x, y), (sx, sy)).is_some() {
                return None;
            }
            let kerb = (1..=6).map(|k| k * 4).find(|&px| {
                let (kx, ky) = at(px);
                !pavement_at(map, kx, ky, layer)
            });
            match kerb {
                _ if !strolling => Some(0),
                None => Some(0),
                // The step's rule: pavement a block and a half on.
                Some(px) => {
                    let ((kx, ky), (fx, fy)) = (at(px), at(px + 44));
                    (ground_at(map, kx, ky, layer) == ground::ROAD
                        && pavement_at(map, fx, fy, layer))
                    .then_some(px)
                }
            }
        };
        let way = if p.blk_ticks > 2 * LEAVE_TICKS {
            None
        } else if p.rounding() {
            Some(p.dodge_side).filter(|&way| leads(way).is_some())
        } else {
            [-ROUND_CAR, ROUND_CAR]
                .into_iter()
                .filter_map(|way| leads(way).map(|l| (l, way)))
                .min_by_key(|&(l, way)| {
                    let w = heading(way);
                    let turned = i64::from(turn(p.angle, w).abs());
                    (l, car.corner_distance(x, y, w) + turned / 4)
                })
                .map(|(_, way)| way)
        };
        p.bent = 0;
        if let Some(way) = way {
            p.angle = heading(way);
            p.dodge = CAR_TICKS;
            p.dodge_side = way;
            let covered =
                |x: i64, y: i64| cars.iter().any(|c| c.layer == layer && c.depth(x, y) > 0);
            if let Some(kerb @ 1..) = leads(way) {
                // The kerb is a corner too: half of them turn back there, and
                // the rest, whom it sends at the car, step off it.
                let back = self.corner(map, p) && {
                    let (ox, oy) = ahead(0, 0, side, 1);
                    ((p.tx - x) >> 16) * (ox >> 8) + ((p.ty - y) >> 16) * (oy >> 8) > 0
                };
                if !back {
                    p.angle = heading(way);
                    (p.tx, p.ty) = ahead(x, y, p.angle, kerb + 16);
                }
            } else if p.mode == mode::IDLE && covered(p.tx, p.ty) {
                // Somewhere to be that the car is standing on.
                p.tx = 0;
                p.ty = 0;
            }
            return;
        }
        // Back the way he came, straight out from the car.
        if p.mode == mode::CROSS {
            p.mode = mode::IDLE;
            p.sub = sub::WANDER;
            p.timer = 3 * 3 / 2;
        }
        p.angle = if strolling { snap_cardinal(side) } else { side };
        p.dodge = 0;
        p.tx = 0;
        p.ty = 0;
        p.blk_ticks = 0;
    }

    /// The cadence: the run cycle from speed 3.
    fn cadence(p: &mut Ped) {
        if p.speed > 0 {
            p.frame_tick += 1;
            if p.frame_tick >= if p.speed >= 3 { RUN_TICKS } else { WALK_TICKS } {
                p.frame_tick = 0;
                p.frame = (p.frame + 1) & 7;
            }
        }
    }

    /// The step along his heading, and what refuses it.
    fn step(&mut self, p: &mut Ped, here: u8, map: &SimMap, i: usize, say: &mut dyn FnMut(String)) {
        let a0 = p.angle;
        self.step_on(p, here, map, i, say);
        // Turned away from a wall or out of a jam: a new heading of his
        // own, not a bent one.
        if p.angle != a0 {
            p.bent = 0;
        }
    }

    fn step_on(
        &mut self,
        p: &mut Ped,
        here: u8,
        map: &SimMap,
        i: usize,
        say: &mut dyn FnMut(String),
    ) {
        let v = (UNIT * i64::from(p.speed)) >> 8;
        let nx = p.x + ((i64::from(sin(p.angle)) * v) >> 6);
        let ny = p.y - ((i64::from(cos(p.angle)) * v) >> 6);
        let mut there = ground_at(map, nx, ny, p.layer);
        // A fence or a shut door is a wall to a man on foot.
        if map.wall_cross(p.layer, p.x as i32, p.y as i32, nx as i32, ny as i32) {
            there = ground::BUILDING;
        }
        // A follower goes where the one in front went, the road included.
        let steered =
            p.cop || p.mode == mode::HUNT || p.mode == mode::SENDTO || p.mode == mode::FOLLOW;
        let blocked = if matches!(there, ground::BUILDING | ground::AIR | ground::WATER)
            || (there == ground::FIELD && here != ground::FIELD && !steered)
        {
            true
        } else if there == ground::ROAD
            && here != ground::ROAD
            && p.mode != mode::FLEE
            && !steered
            && p.mode != mode::CROSS
        {
            // A road only with pavement a block and a half beyond it.
            let (fx, fy) = ahead(p.x, p.y, p.angle, 48);
            !pavement_at(map, fx, fy, p.layer)
        } else {
            false
        };
        if blocked && p.mode == mode::FLEE {
            p.angle = (p.angle + 64) & 255;
        } else if blocked && steered {
            // Round it, the other way next time.
            p.angle = (p.angle + if p.stuck & 1 != 0 { 48 } else { -48 }) & 255;
            p.stuck += 1;
        } else if blocked && p.mode == mode::CROSS {
            say(format!(
                "ped: {i} crossing abandoned at ({},{}): ground {there} ahead",
                p.x >> 16,
                p.y >> 16
            ));
            p.mode = mode::IDLE;
            p.sub = sub::WANDER;
            p.speed = 1;
            p.timer = 3 * 3 / 2;
            p.tx = 0;
            p.ty = 0;
            p.angle = (p.angle + 128) & 255;
        } else if blocked {
            // 135 degrees round, and a new gait in three frames.
            p.angle = (p.angle - 96) & 255;
            p.tx = 0;
            p.ty = 0;
            p.timer = 3 * 3 / 2;
            p.stuck = 0;
        } else {
            if nx == p.x && ny == p.y {
                p.stuck += 1;
                if p.stuck > 8 * 3 / 2 {
                    p.angle = (p.angle + 80) & 255;
                    p.stuck = 0;
                }
            } else {
                p.stuck = 0;
            }
            p.x = nx;
            p.y = ny;
        }
    }

    /// The policeman on foot. False when his tick ends here.
    fn cop_brain(&mut self, p: &mut Ped, say: &mut dyn FnMut(String)) -> bool {
        let (d, under) = self.dist_to_player(p);
        p.mode = mode::COP;
        if !self.pl_in_car {
            p.pulling = 0;
        }
        if p.arrest_wait > 0 {
            p.arrest_wait -= 1;
        }
        if under && p.pulling == 0 {
            // Out from under the car first; no arrest from there.
            p.angle = angle_to(self.pl_x, self.pl_y, p.x, p.y);
            p.speed = 2;
            p.arrest = false;
            return false;
        }
        if p.post && d > 192 {
            p.speed = 0;
            p.arrest = false;
            return false;
        }
        if p.exit_wait > 0 {
            p.exit_wait -= 1;
            p.speed = 0;
            p.arrest = false;
            return false;
        }
        if p.cop_cool > 0 {
            p.cop_cool -= 1;
        }
        // Owner, in the original: they open fire at the edge of his screen
        // (about 3 blocks either side, 2 above and below), not at arm's length.
        let (sdx, sdy) = (
            ((self.pl_x - p.x) >> 16).abs(),
            ((self.pl_y - p.y) >> 16).abs(),
        );
        if self.cop_shoot != 0
            && !self.pl_in_car
            && self.pl_layer == p.layer
            && sdx <= COP_FIRE_X_PX
            && sdy <= COP_FIRE_Y_PX
        {
            p.angle = angle_to(p.x, p.y, self.pl_x, self.pl_y);
            p.speed = if d > 40 { 2 } else { 0 };
            p.arrest = false;
            if p.cop_cool == 0 && d > 8 {
                p.shoot_req = true;
                p.shoot_angle = p.angle;
                p.cop_cool = 15;
            }
            if self.cop_shoot >= 2 && d <= COP_ARREST_PX {
                p.execute = true;
            }
        } else if self.pl_in_car && self.pl_layer == p.layer && !self.pl_slow {
            // Owner, in the original: whatever he has done, a cop shoots at his car once it
            // drives off. A pull-out in hand is dropped.
            p.pulling = 0;
            p.arrest = false;
            p.angle = angle_to(p.x, p.y, self.pl_x, self.pl_y);
            // In GTA8 he runs after the car as he fires, while it is in range
            // (docs/M6B_PROBES.md, the recorded chase). A roadblock's stay put.
            p.speed = if !p.post && (41..=192).contains(&d) {
                3
            } else {
                0
            };
            if p.cop_cool == 0 && d <= 192 {
                p.shoot_req = true;
                p.shoot_angle = p.angle;
                p.cop_cool = 15;
            }
        } else if self.pl_in_car && self.pl_layer == p.layer {
            if self.cop_pulls_out {
                // A driver is taken at his door, once the car has all but
                // stopped; BUSTED is the end of the pull.
                let de = ((self.pl_door_x - p.x) >> 16)
                    .abs()
                    .max(((self.pl_door_y - p.y) >> 16).abs());
                if p.pulling > 0 {
                    p.x = self.pl_door_x;
                    p.y = self.pl_door_y;
                    p.angle = angle_to(p.x, p.y, self.pl_x, self.pl_y);
                    p.speed = 0;
                    p.pulling += 1;
                    if p.pulling >= COP_PULL_TICKS && !p.arrest {
                        p.arrest = true;
                        say(format!(
                            "police: pulled out of the car after {} ticks",
                            p.pulling
                        ));
                    }
                } else if de <= COP_DOOR_PX && self.pl_slow && p.arrest_wait == 0 {
                    p.pulling = 1;
                    // "Spread 'em", as he is dragged out (owner, in the original).
                    p.shout = 0x15;
                    p.x = self.pl_door_x;
                    p.y = self.pl_door_y;
                    p.speed = 0;
                    say("police: the cop opens his door".into());
                } else {
                    p.angle = angle_to(p.x, p.y, self.pl_door_x, self.pl_door_y);
                    p.speed = if de > 96 { 3 } else { 2 };
                    if de <= COP_DOOR_PX {
                        p.x = self.pl_door_x;
                        p.y = self.pl_door_y;
                        p.speed = 0;
                    }
                    p.arrest = false;
                }
            } else {
                // Measured by the owner in the original: with him in the car the
                // cop walks up to it while it stands and never pulls him out;
                // once it drives off he shoots at it. Only on foot is he busted.
                p.arrest = false;
                p.pulling = 0;
                let de = ((self.pl_door_x - p.x) >> 16)
                    .abs()
                    .max(((self.pl_door_y - p.y) >> 16).abs());
                p.angle = angle_to(p.x, p.y, self.pl_door_x, self.pl_door_y);
                p.speed = if de <= COP_DOOR_PX {
                    0
                } else if de > 96 {
                    3
                } else {
                    2
                };
            }
        } else if self.pl_layer == p.layer && d <= COP_ARREST_PX && p.arrest_wait == 0 {
            if !p.arrest {
                p.arrest = true;
                p.shout = 0x15;
                say(format!("police: the cop has him, {d} px away"));
            }
            p.speed = 0;
        } else {
            p.angle = angle_to(p.x, p.y, self.pl_x, self.pl_y);
            p.speed = if d > 96 { 3 } else { 2 };
            p.arrest = false;
        }
        true
    }

    /// The script's own person with a target: straight at it over
    /// whatever ground, turning up to a right angle round what is in the
    /// way.
    fn script_brain(&mut self, i: usize, p: &mut Ped, map: &SimMap, say: &mut dyn FnMut(String)) {
        let (tx, ty) = if p.hunt_pl {
            (self.pl_x, self.pl_y)
        } else {
            (p.tx, p.ty)
        };
        let d = ((tx - p.x) >> 16).abs().max(((ty - p.y) >> 16).abs());
        let mut want = angle_to(p.x, p.y, tx, ty);
        if !step_free(map, p, want, 12) {
            const OFF: [i32; 6] = [32, 64, 96, -32, -64, -96];
            let base = if p.wobble < 0 { 3 } else { 0 };
            for k in 0..6 {
                let o = OFF[(base + k) % 6];
                if step_free(map, p, (want + o) & 255, 12) {
                    want = (want + o) & 255;
                    p.wobble = if o < 0 { -1 } else { 1 };
                    break;
                }
            }
        }
        p.angle = want;
        if p.mode == mode::SENDTO {
            p.speed = if d > 8 {
                if p.send_speed != 0 { p.send_speed } else { 2 }
            } else {
                0
            };
            if d <= 8 {
                p.mode = mode::MISSION;
                p.speed = 0;
                p.tx = 0;
                p.ty = 0;
            }
        } else if p.gang != 0 && (p.hunt_pl || self.aims.contains_key(&p.serial)) {
            // A gunman at the player, a ped or a car (docs/MISSION_VM.md,
            // CHANGE_PED_TYPE; docs/M6B_PROBES.md, gang roles). AmiGTA1's
            // routine, its counts twice the original's frames; the standing
            // kind's pair, his first shot at once and his aim measured.
            // "On screen" is the original's box round the player
            // (GANG_REACH_X/Y), wider than his view.
            let at_car = if p.hunt_pl {
                self.pl_in_car
            } else {
                matches!(self.aims.get(&p.serial), Some(Aim::Car(_)))
            };
            let flame = p.weapon == WEAPON_FLAME;
            let (sdx, sdy) = ((self.pl_x - p.x) >> 16, (self.pl_y - p.y) >> 16);
            let on_screen =
                sdx.abs() < GANG_REACH_X && sdy.abs() < GANG_REACH_Y && self.pl_layer == p.layer;
            let near = d < if at_car { 48 } else { 16 };
            p.speed = if p.gang == 1 || near || p.gang_burst {
                0
            } else {
                3
            };
            if p.gang_cool > 0 {
                p.gang_cool -= 1;
            }
            if flame && near && p.gang == 2 {
                // He streams as soon as he is there, whatever was left of
                // the wait between his shots from afar (`ped_weapon.probe`).
                p.gang_cool = p.gang_cool.min(FLAME_STREAM_COOL);
            }
            if !on_screen {
                p.gang_cool = if p.gang == 1 { 0 } else { GANG_REAPPEAR_WAIT };
                p.gang_burst = false;
            } else if p.gang_cool == 0 {
                let mut turn = 0;
                if !at_car && p.gang_miss != 0 {
                    let side = gang_aim_side(self.gang_aim, p.gang_miss);
                    self.gang_aim += 1;
                    if self.gang_aim >= GANG_AIM_TOP {
                        self.gang_aim -= GANG_AIM_WRAP;
                    }
                    let miss = i64::from(p.gang_miss);
                    let r = if d > 32 {
                        miss
                    } else if d > 16 {
                        miss / 2
                    } else {
                        0
                    };
                    if r > 0 && d > 0 {
                        // The miss as whole heading steps (256 to a turn),
                        // rounded up as AmiGTA1 does, so that it passes him
                        // by at least the miss: the original moves its aim
                        // point that far aside, and a step is 3 px at the
                        // edge of his reach. `gang_fire_21`/`_22` missed by
                        // nearer 4 and 2 steps from 2.5 blocks (5 and 3
                        // here); his mark (`weapons::PLAYER_BULLET_PX`)
                        // misses both.
                        turn = ((r * 41 + d - 1) / d) as i32 * side;
                    }
                }
                p.shoot_req = true;
                p.shoot_angle = (angle_to(p.x, p.y, tx, ty) + turn) & 255;
                p.angle = p.shoot_angle;
                say(format!("ped: gunman {i} fires at {d} px"));
                if flame && p.gang == 1 {
                    // One puff at a time, standing (`ped_weapon.probe`).
                    p.gang_cool = FLAME_STAND_COOL;
                    p.gang_burst = false;
                } else if flame && near {
                    // Close in, a stream.
                    p.gang_cool = FLAME_STREAM_COOL;
                    p.gang_burst = false;
                } else if p.gang == 1 {
                    if !p.gang_burst {
                        p.gang_burst = true;
                        p.gang_cool = GANG_PAIR_GAP;
                    } else {
                        p.gang_burst = false;
                        p.gang_cool = GANG_PAIR_COOL;
                    }
                } else {
                    p.gang_cool = if near {
                        GANG_CLOSE_NEAR_COOL
                    } else {
                        GANG_CLOSE_FAR_COOL
                    };
                    p.gang_burst = false;
                }
            }
        } else {
            // A hunter without a gun closes in and stands over him.
            p.speed = if d > 96 {
                3
            } else if d > 20 {
                2
            } else {
                0
            };
        }
    }

    /// The pool as trace lines, one per live ped:
    /// `p <tick> <slot> <x> <y> <layer> <angle> <mode> <sub> <speed> <frame> <corpse> <down> <pull>`.
    pub fn trace_lines(&self, tick: u32) -> Vec<String> {
        self.p
            .iter()
            .enumerate()
            .filter(|(_, p)| p.alive)
            .map(|(i, p)| {
                format!(
                    "p {tick} {i} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
                    p.x,
                    p.y,
                    p.layer,
                    p.angle,
                    p.mode,
                    p.sub,
                    p.speed,
                    p.frame,
                    i32::from(p.corpse),
                    p.down,
                    p.pull,
                    p.shot,
                    p.fall,
                    p.burn
                )
            })
            .collect()
    }

    /// Spawn a policeman on foot at `(x, y)` on `layer` facing `angle`.
    pub fn spawn_cop(&mut self, x: i64, y: i64, layer: i32, angle: i32) -> bool {
        let Some(i) = self.free_slot_forced() else {
            return false;
        };
        self.last = Some(i);
        self.reset(i, x, y, layer, angle, 0);
        let p = &mut self.p[i];
        p.cop = true;
        p.mode = mode::COP;
        p.speed = 3;
        p.arrest_wait = COP_ARREST_WAIT;
        p.exit_wait = COP_EXIT_TICKS;
        p.pulling = 0;
        self.stats.spawned += 1;
        true
    }

    /// Slot index of the most recently spawned ped (used for cop voice selection).
    pub fn last_slot(&self) -> Option<usize> {
        self.last
    }

    /// Keep the last spawned cop posted at a roadblock until the player comes near.
    /// `weapon` is `PED_WEAPON`'s number: a roadblock's cops fire pistols to
    /// three heads and machine guns at four (owner, in the original).
    pub fn post_last_cop(&mut self, weapon: u8) {
        if let Some(i) = self.last
            && let Some(p) = self.p.get_mut(i)
            && p.alive
            && p.cop
        {
            p.post = true;
            p.speed = 0;
            p.weapon = weapon;
        }
    }

    /// Is a cop already posted within a block of `(x, y)`?
    pub fn posted_near(&self, x: i64, y: i64, layer: i32) -> bool {
        self.p.iter().any(|p| {
            p.alive
                && p.post
                && p.layer == layer
                && (p.x - x).abs() < 32 << 16
                && (p.y - y).abs() < 32 << 16
        })
    }

    /// Turn ped `i` (such as a driver dragged out of a police car) into a policeman.
    pub fn make_cop(&mut self, i: usize) {
        if let Some(p) = self.p.get_mut(i)
            && p.alive
            && !p.corpse
        {
            p.cop = true;
            p.remap = 0;
            p.mode = mode::COP;
            p.arrest_wait = COP_ARREST_WAIT;
            p.exit_wait = 0;
            p.pulling = 0;
        }
    }

    /// Set the police shooting rule: 0 arrest, 1 shoot, 2 shoot & execute at close range.
    pub fn set_cop_pulls_out(&mut self, on: bool) {
        self.cop_pulls_out = on;
    }

    pub fn set_cop_shoot(&mut self, mode: i32) {
        self.cop_shoot = mode;
    }

    /// Take the next shot requested by a policeman or gunman on foot.
    pub fn cop_shot(&mut self) -> Option<(usize, i64, i64, i32, i32)> {
        for (i, p) in self.p.iter_mut().enumerate() {
            if p.alive && !p.corpse && (p.cop || p.gang != 0) && p.shoot_req {
                p.shoot_req = false;
                return Some((i, p.x, p.y, p.layer, p.shoot_angle));
            }
        }
        None
    }

    /// Did a policeman execute the player at point-blank range this tick?
    pub fn cop_execute(&mut self) -> bool {
        let mut hit = false;
        for p in &mut self.p {
            if p.alive && p.cop && p.execute {
                p.execute = false;
                hit = true;
            }
        }
        hit
    }

    /// The shouts policemen have to make this tick: `(kind, slot, x, y, layer)`.
    pub fn take_shouts(&mut self) -> Vec<(u8, u8, i64, i64, i32)> {
        let mut out = Vec::new();
        for (i, p) in self.p.iter_mut().enumerate() {
            if p.shout != 0 {
                if p.alive && p.cop {
                    out.push((p.shout, (i % 3) as u8, p.x, p.y, p.layer));
                }
                p.shout = 0;
            }
        }
        out
    }

    /// The nearest living policeman on foot to `(x, y)`: `(slot, x, y, layer)`.
    pub fn nearest_cop(&self, x: i64, y: i64) -> Option<(u8, i64, i64, i32)> {
        self.p
            .iter()
            .enumerate()
            .filter(|(_, p)| p.alive && !p.corpse && p.cop)
            .min_by_key(|(_, p)| ((p.x - x) >> 16).abs() + ((p.y - y) >> 16).abs())
            .map(|(i, p)| ((i % 3) as u8, p.x, p.y, p.layer))
    }

    /// Highest pull progress among policemen currently opening the player's car door.
    pub fn cop_pulling(&self) -> i32 {
        self.p
            .iter()
            .filter(|p| p.alive && !p.corpse && p.cop && p.pulling > 0)
            .map(|p| p.pulling)
            .max()
            .unwrap_or(0)
    }

    /// Did a policeman complete an arrest this tick?
    pub fn cop_event(&mut self) -> bool {
        let mut hit = false;
        for p in &mut self.p {
            if p.alive && p.cop && p.arrest {
                p.arrest = false;
                p.pulling = 0;
                hit = true;
            }
        }
        hit
    }

    /// Stand every policeman on foot down (the bribe, the spray shop): he
    /// drops the chase and wanders off, still in his uniform, and a dead
    /// one stays a dead policeman.
    pub fn clear_cops(&mut self) {
        for p in &mut self.p {
            if !p.alive || !p.cop {
                continue;
            }
            p.cop = false;
            p.uniform = true;
            p.arrest = false;
            p.shoot_req = false;
            p.execute = false;
            p.post = false;
            p.pulling = 0;
            if !p.corpse {
                p.mode = mode::IDLE;
                p.sub = sub::WANDER;
                p.speed = 1;
                p.timer = 0;
            }
        }
    }

    /// The policemen on foot go, as AmiGTA1's `gta_peds_clear_cops` does
    /// when the WASTED or BUSTED card ends and he is put down elsewhere;
    /// their dead stay where they fell.
    pub fn remove_cops(&mut self) {
        for p in &mut self.p {
            if p.alive && p.cop && !p.corpse && !p.mission {
                p.alive = false;
            }
        }
    }

    /// A mission car is put down at `(x, y)` (16.16 world px): everyone on
    /// foot within `r` world px goes, the dead too, as the original does.
    /// The script's own people stay.
    pub fn clear_spot(&mut self, x: i64, y: i64, layer: i32, r: i64) {
        for p in &mut self.p {
            if p.alive && !p.mission && p.layer == layer {
                let (dx, dy) = ((p.x - x) >> 16, (p.y - y) >> 16);
                if dx * dx + dy * dy <= r * r {
                    p.alive = false;
                }
            }
        }
    }

    /// Number of living policemen on foot.
    pub fn cops_out(&self) -> usize {
        self.p
            .iter()
            .filter(|p| p.alive && !p.corpse && p.cop)
            .count()
    }

    pub(crate) fn pursuing_officers(&self) -> usize {
        self.p
            .iter()
            .filter(|p| {
                p.alive
                    && !p.corpse
                    && p.cop
                    && !p.post
                    && p.layer == self.pl_layer
                    && (p.x - self.pl_x).abs().max((p.y - self.pl_y).abs()) <= (8 << 21)
            })
            .count()
    }

    /// Revive a dead pedestrian (when an ambulance medic finishes treatment).
    pub fn revive(&mut self, i: usize) {
        let Some(p) = self.p.get_mut(i) else {
            return;
        };
        if !p.alive || !p.corpse {
            return;
        }
        p.corpse = false;
        p.bled = false;
        p.cop = false;
        p.svc_q = 0;
        p.mode = mode::IDLE;
        p.sub = sub::WANDER;
        p.speed = 1;
        p.timer = 0;
        p.burn = 0;
        p.shot = 0;
        p.fall = 0;
        p.down = 0;
        p.tx = 0;
        p.ty = 0;
    }

    /// Spawn a mission/service pedestrian that will not despawn offscreen.
    pub fn spawn_mission(&mut self, x: i64, y: i64, layer: i32, angle: i32) -> Option<u64> {
        let i = self.spawn_mission_slot(x, y, layer, angle, -1)?;
        Some(self.p[i].serial)
    }

    pub(crate) fn spawn_mission_slot(
        &mut self,
        x: i64,
        y: i64,
        layer: i32,
        angle: i32,
        remap: i32,
    ) -> Option<usize> {
        let i = self.free_slot_for_mission()?;
        self.last = Some(i);
        self.reset(i, x, y, layer, angle, remap);
        self.next_serial += 1;
        let serial = self.next_serial;
        let p = &mut self.p[i];
        p.serial = serial;
        p.mission = true;
        p.mode = mode::MISSION;
        p.speed = 0;
        self.stats.spawned += 1;
        Some(i)
    }

    pub(crate) fn by_serial(&self, serial: u64) -> Option<usize> {
        if serial == 0 {
            return None;
        }
        self.p.iter().position(|p| p.alive && p.serial == serial)
    }

    pub fn find(&self, serial: u64) -> Option<(i64, i64, i32, bool)> {
        let i = self.by_serial(serial)?;
        let p = &self.p[i];
        Some((p.x, p.y, p.layer, p.corpse || p.shot != 0))
    }

    /// Has the ped with this serial gone under the water? He does not come
    /// up again ([`DROWN_TICKS`] later he is gone).
    pub fn under_water(&self, serial: u64) -> bool {
        self.by_serial(serial).is_some_and(|i| self.p[i].drown > 0)
    }

    pub fn take_mission(&mut self, serial: u64) -> bool {
        let Some(i) = self.by_serial(serial) else {
            return false;
        };
        self.p[i] = Ped::default();
        self.killers.remove(&serial);
        self.script_types.remove(&serial);
        self.aims.remove(&serial);
        true
    }

    pub fn mission_ai(
        &mut self,
        serial: u64,
        ai_mode: i32,
        tx: i64,
        ty: i64,
        on_player: bool,
    ) -> bool {
        let Some(i) = self.by_serial(serial) else {
            return false;
        };
        let p = &mut self.p[i];
        if p.corpse || p.shot != 0 {
            return false;
        }
        p.hunt_pl = on_player;
        p.tx = tx;
        p.ty = ty;
        self.aims.remove(&serial);
        match ai_mode {
            1 => {
                p.mode = mode::HUNT;
                p.speed = 3;
            }
            2 => {
                p.mode = mode::SENDTO;
                p.speed = if p.send_speed != 0 { p.send_speed } else { 2 };
            }
            _ => {
                p.mode = mode::MISSION;
                p.speed = 0;
            }
        }
        true
    }

    /// The gun a script's ped type carries: the kind (1 fires bursts
    /// standing, 2 closes in and fires single shots) and how far off he
    /// aims, px. AmiGTA1's `gta_peds_set_gang` for 1, 8 and 21 to 40;
    /// Carnage3D's `docs/ped.txt` for the rest: 11 shoots without
    /// chasing, 12 is a guard who shoots at his car, 13 chases it as well,
    /// 41 to 43 are the player's guards and 44 to 46 his assassins, each
    /// trio bad, good and excellent, as 21 to 26 are. Any other type
    /// carries none (ours: AmiGTA1 leaves the old one, so a gunman made a
    /// passer-by would keep firing).
    fn gang_for(script_type: u8) -> (u8, u8) {
        match script_type {
            1 | 11 | 12 | 21 | 41 => (1, 8),
            22 | 42 => (1, 4),
            23 | 43 => (1, 0),
            8 | 13 | 24 | 27..=40 | 44 => (2, 8),
            25 | 45 => (2, 4),
            26 | 46 => (2, 0),
            _ => (0, 0),
        }
    }

    /// `CHANGE_PED_TYPE`, or a `PED` declaration's type: what the ped
    /// with `serial` does from now on, by the script's type `ty`
    /// (docs/MISSION_VM.md, CHANGE_PED_TYPE):
    /// - the gunmen, 1, 8, 11 to 13 and 21 to 46, go for the goal (the
    ///   player, a ped or a car, followed where it goes, or a place) and
    ///   fire at it, the guards (1, 11, 12, 21 to 23, 41 to 43) from where
    ///   they stand; at a place they hold fire, and with no goal they
    ///   stand;
    /// - 2 walks to the car he is given;
    /// - 4, 6 and 10 walk about as a passer-by does, never let go;
    /// - 5 keeps behind the ped (or the player) he is given;
    /// - 7 runs from the goal, the player when there is none, for good;
    /// - the rest (0, 9) stand.
    ///
    /// The original's modes agree (`ped_score.sh`): 3 for those who stand,
    /// 4 for those who go for a goal or follow, 2 for 6 and 10, 1 for 7.
    ///
    /// False when there is no such ped on his feet.
    pub fn change_type(&mut self, serial: u64, ty: i32, goal: Goal) -> bool {
        let Some(i) = self.by_serial(serial) else {
            return false;
        };
        let ty = u8::try_from(ty).unwrap_or(0);
        let (pl_x, pl_y) = (self.pl_x, self.pl_y);
        let p = &mut self.p[i];
        if p.corpse || p.shot != 0 {
            return false;
        }
        let (gang, miss) = Self::gang_for(ty);
        p.gang = gang;
        p.gang_miss = miss;
        p.gang_burst = false;
        p.gang_cool = 0;
        p.hunt_pl = false;
        p.on_player = false;
        p.ahead = -1;
        p.tx = 0;
        p.ty = 0;
        p.panic = 0;
        let at = match goal {
            Goal::None => None,
            Goal::Player => Some((pl_x, pl_y)),
            Goal::Ped { x, y, .. } | Goal::Car { x, y, .. } | Goal::Point { x, y } => Some((x, y)),
        };
        let aim = match goal {
            Goal::Ped { slot, .. } => self
                .p
                .get(slot)
                .filter(|q| q.alive && q.serial != 0)
                .map(|q| Aim::Ped(q.serial)),
            Goal::Car { serial, .. } => Some(Aim::Car(serial)),
            _ => None,
        };
        let p = &mut self.p[i];
        self.aims.remove(&serial);
        match ty {
            1 | 8 | 11..=13 | 21..=46 if at.is_some() => {
                let (x, y) = at.unwrap_or_default();
                p.hunt_pl = goal == Goal::Player;
                p.tx = x;
                p.ty = y;
                p.mode = mode::HUNT;
                p.speed = 3;
                if let Some(aim) = aim
                    && gang != 0
                {
                    self.aims.insert(serial, aim);
                }
            }
            2 if at.is_some() => {
                if let Some(Aim::Car(car)) = aim {
                    self.aims.insert(serial, Aim::Car(car));
                }
                let (x, y) = at.unwrap_or_default();
                p.tx = x;
                p.ty = y;
                p.mode = mode::SENDTO;
                p.speed = if p.send_speed != 0 { p.send_speed } else { 2 };
            }
            4 | 6 | 10 => {
                p.mode = mode::IDLE;
                p.sub = sub::WANDER;
                p.speed = 1;
                p.timer = 0;
            }
            5 if at.is_some() => {
                p.mode = mode::FOLLOW;
                p.on_player = goal == Goal::Player;
                if let Goal::Ped { slot, .. } = goal {
                    p.ahead = slot as i32;
                }
            }
            TYPE_FLEE => {
                p.hunt_pl = matches!(goal, Goal::Player | Goal::None);
                let (fx, fy) = at.unwrap_or((pl_x, pl_y));
                p.mode = mode::FLEE;
                p.gx = fx;
                p.gy = fy;
                p.flee_aim = 0;
                p.speed = 4;
                if (p.x >> FP) != (fx >> FP) || (p.y >> FP) != (fy >> FP) {
                    p.angle = angle_to(fx, fy, p.x, p.y);
                }
            }
            _ => {
                p.mode = mode::MISSION;
                p.speed = 0;
            }
        }
        self.script_types.insert(serial, ty);
        true
    }

    pub fn set_weapon(&mut self, serial: u64, weapon: u8) -> bool {
        let Some(i) = self.by_serial(serial) else {
            return false;
        };
        self.p[i].weapon = weapon;
        true
    }

    pub fn set_uniform(&mut self, serial: u64) -> bool {
        let Some(i) = self.by_serial(serial) else {
            return false;
        };
        self.p[i].uniform = true;
        self.p[i].remap = 0;
        true
    }

    pub fn set_remap(&mut self, serial: u64, remap: i32) -> bool {
        let Some(i) = self.by_serial(serial) else {
            return false;
        };
        self.p[i].remap = remap;
        true
    }

    pub fn set_speed(&mut self, serial: u64, speed: i32) -> bool {
        let Some(i) = self.by_serial(serial) else {
            return false;
        };
        self.p[i].send_speed = speed.clamp(1, 4);
        true
    }

    pub fn at(&self, serial: u64, x: i64, y: i64, tol_px: i32) -> bool {
        let Some(i) = self.by_serial(serial) else {
            return false;
        };
        let p = &self.p[i];
        if p.corpse || p.shot != 0 {
            return false;
        }
        let r = i64::from(tol_px) << FP;
        (p.x - x).abs() <= r && (p.y - y).abs() <= r
    }

    /// Lying on the ground alive: after a punch's fall, a pull out of a car
    /// or a tumble off a bike, until he gets up. The fall itself does not
    /// count, as AmiGTA1's `gta_peds_stunned` counts only the lying
    /// (https://github.com/angree/AmiGTA1, `native/gta_peds.c`).
    pub fn stunned(&self, serial: u64) -> bool {
        let Some(i) = self.by_serial(serial) else {
            return false;
        };
        let p = &self.p[i];
        !p.corpse && p.shot == 0 && p.down > 0
    }
}

impl SimHash for Ped {
    fn sim_hash(&self, h: &mut StateHasher) {
        for v in [
            self.x,
            self.y,
            self.tx,
            self.ty,
            self.gx,
            self.gy,
            self.pull_cx,
            self.pull_cy,
        ] {
            h.bytes(&v.to_le_bytes());
        }
        for v in [
            self.layer,
            self.angle,
            self.frame,
            self.frame_tick,
            self.remap,
            self.mode,
            self.gang_cool,
            self.send_speed,
            self.sub,
            self.speed,
            self.timer,
            self.wobble,
            self.stuck,
            self.dodge,
            self.dodge_side,
            self.bent,
            self.blk_x,
            self.blk_y,
            self.blk_ticks,
            self.offscreen,
            self.flee_aim,
            self.down,
            self.pull,
            self.pull_tick,
            self.pull_face,
            self.pull_model as i32,
            self.shot,
            self.shot_step,
            self.shot_tick,
            self.shot_dir,
            self.fall,
            self.panic,
            self.burn,
            self.burn_frame,
            self.burn_tick,
            self.cop_cool,
            self.arrest_wait,
            self.shoot_angle,
            self.exit_wait,
            self.pulling,
            self.drown,
            self.ahead,
        ] {
            h.i32(v);
        }
        for (cx, cy) in self.crumbs {
            h.i32(cx);
            h.i32(cy);
        }
        h.bytes(&self.serial.to_le_bytes());
        for v in [
            self.svc_q,
            self.gang,
            self.gang_miss,
            self.weapon,
            self.line,
            self.crumb_at,
        ] {
            h.u8(v);
        }
        h.bool(self.on_player);
        for v in [
            self.alive,
            self.mission,
            self.hunt_pl,
            self.gang_burst,
            self.corpse,
            self.bled,
            self.cop,
            self.uniform,
            self.arrest,
            self.shoot_req,
            self.execute,
            self.post,
            self.cross_axis_x,
            self.burn_owed,
        ] {
            h.bool(v);
        }
    }
}

impl SimHash for Peds {
    fn sim_hash(&self, h: &mut StateHasher) {
        h.u32(self.p.len() as u32);
        for p in &self.p {
            p.sim_hash(h);
        }
        for v in [self.next_serial, self.rng, self.remap_next as u64] {
            h.bytes(&v.to_le_bytes());
        }
        for v in [
            self.view_hw,
            self.view_hh,
            self.player_angle,
            self.gait_wheel,
            self.spawn_edge,
            self.spawn_dir,
            self.punch_wheel,
            self.pl_layer,
            self.pl_face,
            self.cross_rr,
            self.cop_shoot,
            self.gang_aim,
        ] {
            h.i32(v);
        }
        for v in [
            self.pl_x,
            self.pl_y,
            self.pl_door_x,
            self.pl_door_y,
            self.pl_hl,
            self.pl_hw,
        ] {
            h.bytes(&v.to_le_bytes());
        }
        for v in [
            self.player_moving,
            self.fidget,
            self.spawned_since_retire,
            self.pl_in_car,
            self.pl_slow,
            self.gang_side,
            self.krishnas,
        ] {
            h.bool(v);
        }
        h.i32(self.last.map_or(-1, |i| i as i32));
        h.u32(self.made);
        h.u32(self.cap as u32);
        h.i32(self.leader.map_or(-1, |i| i as i32));
        h.u32(self.owed.len() as u32);
        for &k in &self.owed {
            h.u8(k);
        }
        // Only once somebody named has died, so earlier runs hash as before.
        if !self.killers.is_empty() {
            h.u32(self.killers.len() as u32);
            for (&serial, &k) in &self.killers {
                h.bytes(&serial.to_le_bytes());
                let by = match k {
                    Killer::Player => u64::MAX,
                    Killer::Ped(s) => s,
                };
                h.bytes(&by.to_le_bytes());
            }
        }
        // Likewise only once the script has typed somebody.
        if !self.script_types.is_empty() {
            h.u32(self.script_types.len() as u32);
            for (&serial, &ty) in &self.script_types {
                h.bytes(&serial.to_le_bytes());
                h.u8(ty);
            }
        }
        // Moving mission goals.
        if !self.aims.is_empty() {
            h.u32(self.aims.len() as u32);
            for (&serial, &aim) in &self.aims {
                h.bytes(&serial.to_le_bytes());
                let (kind, of) = match aim {
                    Aim::Ped(s) => (0, s),
                    Aim::Car(s) => (1, s),
                };
                h.u8(kind);
                h.bytes(&of.to_le_bytes());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_types_take_the_originals_numbers_and_score_by_them() {
        use score::kind;
        // ped_score.sh's table: script type, AI type, what killing pays as.
        for (ty, ai, k) in [
            (0, 25, kind::CIVILIAN),
            (1, 24, kind::TYPE_9),
            (2, 53, kind::CIVILIAN),
            (6, 36, kind::CIVILIAN),
            (8, 28, kind::TYPE_9),
            (10, 35, kind::CIVILIAN),
            (11, 49, kind::UNPAID),
            (12, 48, kind::AI_48),
            (13, 57, kind::CIVILIAN),
            (22, 26, kind::TYPE_9),
            (23, 27, kind::TYPE_9),
            (26, 30, kind::TYPE_9),
            (41, 41, kind::UNPAID),
            (42, 44, kind::UNPAID),
            (44, 43, kind::UNPAID),
            (46, 47, kind::UNPAID),
        ] {
            assert_eq!(ai_type(ty), ai, "{ty}");
            assert_eq!(ai_score_kind(ai_type(ty)), k, "{ty}");
        }
        // ped_on_types.probe: a FUTUREPED of type 9 reads 34. What a kill
        // of one pays is not measured; 34 pays as a passer-by.
        assert_eq!(ai_type(9), 34);
        // The Krishna types themselves cannot be reached by a script.
        assert!((0..=255).all(|t| ai_score_kind(ai_type(t)) != kind::KRISHNA));
    }

    #[test]
    fn a_mission_ped_is_made_with_every_passer_by_in_view() {
        // Four passers-by, all on screen, one of them in a Krishna line.
        let mut peds = Peds::new(1, 4);
        for p in &mut peds.p {
            p.alive = true;
            p.offscreen = 0;
        }
        peds.p[0].line = line::LEADER;
        // The cop and the driver out of a car wait for somebody to leave
        // the view; the script's ped takes the first in it.
        assert_eq!(peds.free_slot_forced(), None);
        assert_eq!(peds.spawn_mission_slot(0, 0, 2, 0, -1), Some(1));
        // Somebody out of sight still goes first.
        peds.p[3].offscreen = 5;
        assert_eq!(peds.spawn_mission_slot(0, 0, 2, 0, -1), Some(3));
        // Nobody of the script's or of the line is let go.
        assert_eq!(peds.spawn_mission_slot(0, 0, 2, 0, -1), Some(2));
        assert_eq!(peds.spawn_mission_slot(0, 0, 2, 0, -1), None);
    }

    #[test]
    fn guards_and_friends_take_carnage3ds_sides_and_guns() {
        for (ty, want) in [
            (1, Side::Enemy),
            (11, Side::Enemy),
            (12, Side::Enemy),
            (13, Side::Enemy),
            (26, Side::Enemy),
            (41, Side::Friend),
            (46, Side::Friend),
            (0, Side::Neutral),
            (4, Side::Neutral),
            (7, Side::Neutral),
        ] {
            assert_eq!(side(ty), want, "type {ty}");
        }
        // Kind (1 stands, 2 closes in) and aim, bad to excellent.
        for (ty, gun) in [
            (11, (1, 8)),
            (12, (1, 8)),
            (13, (2, 8)),
            (41, (1, 8)),
            (42, (1, 4)),
            (43, (1, 0)),
            (44, (2, 8)),
            (45, (2, 4)),
            (46, (2, 0)),
            (0, (0, 0)),
            (9, (0, 0)),
        ] {
            assert_eq!(Peds::gang_for(ty), gun, "type {ty}");
        }
    }

    #[test]
    fn a_bullet_passes_through_the_shooters_own_side_but_a_flame_does_not() {
        // Who fires (the player for None), at whom 10 px south of him, a
        // bullet or not, and whether it hits.
        let cases = [
            (Some(22), Some(25), true, false),
            (Some(22), Some(25), false, true),
            (Some(22), Some(42), true, true),
            (Some(22), Some(4), true, true),
            (Some(22), None, true, true),
            (Some(42), Some(25), true, true),
            (Some(42), Some(45), true, false),
            (None, Some(42), true, false),
            (None, Some(42), false, true),
            (None, Some(25), true, true),
            (Some(0), Some(0), true, true),
        ];
        for (shooter, victim, bullet, hits) in cases {
            let mut peds = Peds::new(1, 8);
            let mut make = |y: i64, ty: Option<i32>| {
                let s = peds.spawn_mission(100 << 16, y << 16, 2, 0).unwrap();
                if let Some(ty) = ty {
                    assert!(peds.change_type(s, ty, Goal::None));
                }
                s
            };
            let owner = shooter.map(|ty| make(100, Some(ty)));
            let target = make(110, victim);
            let owner = owner.and_then(|s| peds.by_serial(s));
            let target = peds.by_serial(target);
            let hit = peds.hit_segment(100 << 16, 100 << 16, 128, 20, 2, 2, owner, bullet);
            assert_eq!(
                hit.is_some(),
                hits,
                "{shooter:?} at {victim:?}, bullet {bullet}"
            );
            if hits {
                assert_eq!(hit, target);
            }
            assert_eq!(
                peds.friend_shot(owner),
                shooter.is_some_and(|t| side(t as u8) == Side::Friend)
            );
        }
    }

    #[test]
    fn a_gunman_follows_his_ped_or_car_and_stands_once_it_is_gone() {
        let mut peds = Peds::new(1, 8);
        let g = peds.spawn_mission(100 << 16, 100 << 16, 2, 0).unwrap();
        let t = peds.spawn_mission(140 << 16, 100 << 16, 2, 0).unwrap();
        let (gi, ti) = (peds.by_serial(g).unwrap(), peds.by_serial(t).unwrap());
        let at_ped = Goal::Ped {
            slot: ti,
            x: 140 << 16,
            y: 100 << 16,
        };

        // A friend's assassin after a ped: followed where he goes.
        assert!(peds.change_type(g, 44, at_ped));
        assert_eq!(peds.aims.get(&g), Some(&Aim::Ped(t)));
        assert_eq!((peds.p[gi].mode, peds.p[gi].gang), (mode::HUNT, 2));
        peds.p[ti].x = 160 << 16;
        peds.refresh_aims(&|_| None);
        assert_eq!((peds.p[gi].tx, peds.p[gi].ty), (160 << 16, 100 << 16));
        // Dead, he is no goal: the gunman stands with his gun down.
        peds.p[ti].corpse = true;
        peds.refresh_aims(&|_| None);
        assert!(peds.aims.is_empty());
        assert_eq!((peds.p[gi].mode, peds.p[gi].speed), (mode::MISSION, 0));

        // A guard at his car, while it stands.
        let at_car = Goal::Car {
            serial: 77,
            x: 120 << 16,
            y: 90 << 16,
        };
        assert!(peds.change_type(g, 12, at_car));
        assert_eq!(peds.aims.get(&g), Some(&Aim::Car(77)));
        assert_eq!(peds.p[gi].gang, 1);
        peds.refresh_aims(&|s| (s == 77).then_some((200 << 16, 120 << 16)));
        assert_eq!((peds.p[gi].tx, peds.p[gi].ty), (200 << 16, 120 << 16));
        peds.refresh_aims(&|_| None);
        assert!(peds.aims.is_empty(), "written off");
        assert_eq!(peds.p[gi].mode, mode::MISSION);

        // A place is no aim; nor is a goal for a type with no gun.
        let place = Goal::Point {
            x: 120 << 16,
            y: 90 << 16,
        };
        assert!(peds.change_type(g, 41, place));
        assert_eq!(peds.p[gi].mode, mode::HUNT);
        assert!(peds.aims.is_empty());
        peds.p[ti].corpse = false;
        assert!(peds.change_type(g, 5, at_ped));
        assert!(peds.aims.is_empty());

        // A new type, a walk or going away drops the aim.
        assert!(peds.change_type(g, 13, at_car));
        assert!(peds.change_type(g, 4, Goal::None));
        assert!(peds.aims.is_empty());
        assert!(peds.change_type(g, 13, at_car));
        assert!(peds.mission_ai(g, 2, 0, 0, false));
        assert!(peds.aims.is_empty());
        assert!(peds.change_type(g, 13, at_car));
        assert!(peds.take_mission(g));
        assert!(peds.aims.is_empty());

        // A gunman gone from the pool, whatever took him, loses his aim.
        let g = peds.spawn_mission(100 << 16, 100 << 16, 2, 0).unwrap();
        assert!(peds.change_type(g, 13, at_car));
        let gi = peds.by_serial(g).unwrap();
        peds.p[gi] = Ped::default();
        peds.refresh_aims(&|_| Some((0, 0)));
        assert!(peds.aims.is_empty());
    }

    #[test]
    fn a_standing_gunman_fires_pairs_and_misses_as_gta8_did() {
        // `gang_fire_21` in ppc-sim: the player stands on a road, a type-21
        // gunman 2.5 blocks east (80 px) aims at him (docs/M6B_PROBES.md,
        // gang roles).
        let map = ground_patch(ground::ROAD, 16);
        let layer = map.stand_layer(12, 12).unwrap();
        let (px, py) = ((12 * 32 + 16) << 16, (12 * 32 + 16) << 16);
        let mut peds = Peds::new(1, 1);
        peds.set_view(0, 0, 0, false);
        peds.set_player(px, py, layer, None, (0, 0), false);
        let g = peds.spawn_mission(px + (80 << 16), py, layer, 192).unwrap();
        assert!(peds.change_type(g, 21, Goal::Player));
        let green = |_| true;
        let ctx = TickCtx {
            map: &map,
            cars: &[],
            standing: &[],
            cam: (px, py),
            green: &green,
        };
        let mut shots = Vec::new();
        for tick in 0..400 {
            peds.tick(&ctx, &mut |_| {});
            if let Some((_, _, _, _, a)) = peds.cop_shot() {
                shots.push((tick, a));
            }
        }
        let ticks: Vec<i32> = shots.iter().map(|&(t, _)| t).collect();
        // The first at once, the second 15 frames on, the next pair 50
        // frames after it.
        assert_eq!(ticks[..5], [0, 30, 130, 160, 260]);
        // Due west is 192. The original's first two passed south of him,
        // the third north and the fourth hit; 5 steps each from here.
        let west = angle_to(px + (80 << 16), py, px, py);
        assert_eq!(west, 192);
        let turns: Vec<i32> = shots.iter().take(5).map(|&(_, a)| a - west).collect();
        assert_eq!(turns, [-5, -5, 5, 0, -5]);
        let (_, y) = ahead(px + (80 << 16), py, west - 5, 80);
        assert!(
            y > py + (8 << 16),
            "a turn back passes south of him, clear of his body: {y}"
        );
    }

    #[test]
    fn the_gunmens_aim_runs_in_gta8s_order() {
        // `gang_fire_peds_21`/`_22`, 60 shots each, read from the frames:
        // S south of the man (a turn back), N north, H a hit.
        let read = |miss: u8, n: i32| {
            let mut aim = 0;
            (0..n)
                .map(|_| {
                    let c = match gang_aim_side(aim, miss) {
                        -1 => 'S',
                        1 => 'N',
                        _ => 'H',
                    };
                    aim += 1;
                    if aim >= GANG_AIM_TOP {
                        aim -= GANG_AIM_WRAP;
                    }
                    c
                })
                .collect::<String>()
        };
        assert_eq!(
            read(8, 60),
            "SSNHSSNNSSHNSSNNSSNNSSNNHSNNSSNNSSNNSSHNSSNNSSNNSSNNHSNNSSNN"
        );
        assert_eq!(read(4, 60), "SSNH".repeat(15));
    }

    #[test]
    fn a_standing_gunman_fires_from_4_blocks_east_or_3_north_and_no_further() {
        // `gang_fire_21_e40`/`_e43` and `_n30`/`_n35` in ppc-sim: he fired
        // from the nearer of each pair of places, never the further.
        let map = ground_patch(ground::ROAD, 24);
        let layer = map.stand_layer(12, 12).unwrap();
        let (px, py) = ((12 * 32 + 16) << 16, (12 * 32 + 16) << 16);
        let fires = |dx: i64, dy: i64| {
            let mut peds = Peds::new(1, 1);
            peds.set_view(0, 0, 0, false);
            peds.set_player(px, py, layer, None, (0, 0), false);
            let (gx, gy) = (px + (dx << 16), py + (dy << 16));
            let g = peds
                .spawn_mission(gx, gy, layer, angle_to(gx, gy, px, py))
                .unwrap();
            assert!(peds.change_type(g, 21, Goal::Player));
            let green = |_| true;
            let ctx = TickCtx {
                map: &map,
                cars: &[],
                standing: &[],
                cam: (px, py),
                green: &green,
            };
            (0..200).any(|_| {
                peds.tick(&ctx, &mut |_| {});
                peds.cop_shot().is_some()
            })
        };
        assert!(fires(4 * 32, 0));
        assert!(!fires(43 * 32 / 10, 0));
        assert!(fires(0, -3 * 32));
        assert!(!fires(0, -35 * 32 / 10));
    }

    #[test]
    fn a_gunman_made_a_passer_by_puts_his_gun_away() {
        let mut peds = Peds::new(1, 4);
        let serial = peds.spawn_mission(0, 0, 2, 0).unwrap();
        let i = peds.by_serial(serial).unwrap();
        assert!(peds.change_type(serial, 25, Goal::Player));
        assert_eq!((peds.p[i].gang, peds.p[i].gang_miss), (2, 4));
        assert_eq!(peds.p[i].mode, mode::HUNT);
        assert_eq!(peds.kill_kind(i), score::kind::TYPE_9);
        assert!(peds.change_type(serial, 4, Goal::None));
        assert_eq!(peds.p[i].gang, 0);
        assert_eq!(peds.p[i].mode, mode::IDLE);
        assert_eq!(peds.kill_kind(i), score::kind::CIVILIAN);
        // A hunter with nothing to go for stands.
        assert!(peds.change_type(serial, 21, Goal::None));
        assert_eq!(peds.p[i].mode, mode::MISSION);
        assert!(peds.take_mission(serial));
        assert!(peds.script_types.is_empty());
    }

    #[test]
    fn the_pool_keeps_amigta1_density() {
        assert_eq!(Peds::cap_for(SimView::AMIGTA1), 12);
        assert_eq!(Peds::cap_for(SimView::GAME), GAME_PEDS_REST);
        assert_eq!(
            Peds::cap_for(SimView::GAME.at(crate::view::ZOOM_MAX)),
            GAME_PEDS_MAX
        );
        // Between rest and the widest zoom the crowd grows steadily.
        let mid = Peds::cap_for(SimView::GAME.at(crate::view::ZOOM_ONE * 3 / 2));
        assert!(
            (GAME_PEDS_REST..GAME_PEDS_MAX).contains(&mid),
            "mid-zoom cap {mid}"
        );
    }

    /// A map of `n`×`n` blocks of `kind` ground from block (8, 8), the rest air.
    fn ground_patch(kind: u8, n: u8) -> SimMap {
        use crate::map::WallTiles;
        use ppc_formats::cmp::{Block, Cmp, CmpBuilder};
        let mut b = CmpBuilder::new(1);
        for by in 8..8 + n {
            for bx in 8..8 + n {
                b.set(
                    bx,
                    by,
                    1,
                    Block {
                        faces: [0, 0, 0, 0, 1],
                        ..Default::default()
                    },
                )
                .set(
                    bx,
                    by,
                    2,
                    Block {
                        type_map: (u16::from(kind) << 4) | 0x0F,
                        ..Default::default()
                    },
                );
            }
        }
        SimMap::new(Cmp::parse(&b.build()).unwrap(), WallTiles::NONE)
    }

    #[test]
    fn the_crowd_is_held_to_the_pavement_in_view() {
        let (hw, hh) = (SimView::GAME.half_w, SimView::GAME.half_h);
        // The cap a fresh game-view pool gets from a map, camera on a block.
        let cap_on = |map: &SimMap, b: i32| {
            let mut peds = Peds::new(1, GAME_PEDS_REST);
            peds.set_view(hw, hh, 0, true);
            peds.view_cap(map, b, b)
        };
        // An 8x8 patch of pavement carries one ped per PAVEMENT_PER_PED blocks.
        let patch = ground_patch(ground::PAVEMENT, 8);
        assert_eq!(cap_on(&patch, 12), 64 / PAVEMENT_PER_PED);
        // Water and rooftops carry none, but the floor stays.
        let water = ground_patch(ground::AIR, 6);
        assert_eq!(cap_on(&water, 10), AMIGTA1_PEDS);
        // A view with plenty of pavement keeps the whole cap.
        let plaza = ground_patch(ground::PAVEMENT, 24);
        assert_eq!(cap_on(&plaza, 20), GAME_PEDS_REST);
        // AmiGTA1's pool of 12 is never touched.
        let mut ami = Peds::new(1, AMIGTA1_PEDS);
        ami.set_view(SimView::AMIGTA1.half_w, SimView::AMIGTA1.half_h, 0, true);
        assert_eq!(ami.view_cap(&patch, 10, 10), AMIGTA1_PEDS);
    }

    #[test]
    fn a_spawn_is_refused_beside_a_crowd() {
        let map = ground_patch(ground::PAVEMENT, 8);
        let layer = map.stand_layer(11, 11).unwrap();
        // A one-block view on block (11, 11): every edge block is within
        // CROWD_RADIUS of the middle, so a crowd there shuts them all.
        let try_spawns = |peds: &mut Peds| (0..200).any(|_| peds.spawn_one(&map, 11, 11));
        let mut peds = Peds::new(1, GAME_PEDS_REST);
        peds.set_view(0, 0, 0, false);
        for (k, p) in peds.p.iter_mut().take(CROWD_LIMIT).enumerate() {
            p.alive = true;
            p.layer = layer;
            p.x = ((11 * 32 + 8 + 6 * k as i64) << 16) as _;
            p.y = ((11 * 32 + 16) << 16) as _;
        }
        assert!(!try_spawns(&mut peds), "spawned into a full crowd");
        // One fewer, and room is made.
        peds.p[0].alive = false;
        assert!(try_spawns(&mut peds), "no one spawned beside a thin crowd");
    }

    #[test]
    fn the_generator_is_amigta1s() {
        // AmiGTA1's rng_next from seed 777, worked by hand.
        let mut p = Peds::new(SEED, 1);
        let s = 777u64.wrapping_mul(1_103_515_245).wrapping_add(12345);
        assert_eq!(p.rand(), (s >> 16) & 0x7FFF);
    }

    #[test]
    fn frames_follow_the_state() {
        let mut p = Ped {
            alive: true,
            pull: -1,
            speed: 1,
            frame: 3,
            ..Ped::default()
        };
        assert_eq!(p.sprite_frame(), 3);
        p.speed = 3;
        assert_eq!(p.sprite_frame(), 11);
        p.speed = 0;
        assert_eq!(p.sprite_frame(), 98);
        p.down = 5;
        assert_eq!(p.sprite_frame(), frame::LIES);
        p.corpse = true;
        assert_eq!(p.sprite_frame(), frame::BODY);
        p.pull = 3;
        assert_eq!(p.sprite_frame(), 46);
        p.pull = -1;
        p.corpse = false;
        p.down = 0;
        p.cop = true;
        assert_eq!(p.sprite_frame(), 98 + frame::COP_SET);
    }

    #[test]
    fn slow_moving_car_squashes_uniform_ped_but_shoves_normal_ped() {
        let mut peds = Peds::new(1, 8);
        let cop_look = peds.spawn_mission(100 << 16, 100 << 16, 2, 0).unwrap();
        assert!(peds.set_uniform(cop_look));
        let ci = peds.by_serial(cop_look).unwrap();

        // Stationary car does not kill a PED_POLICE ped.
        let hits = peds.ram(100 << 16, 100 << 16, 0, 8, 5, 2, 0);
        assert!(hits.is_empty());
        assert!(!peds.p[ci].corpse);

        // Moving slower than RUN_OVER_SPEED squashes the uniform ped without cop stats.
        let hits = peds.ram(100 << 16, 100 << 16, 0, 8, 5, 2, 1);
        assert_eq!(hits.len(), 1);
        assert!(peds.p[ci].corpse);
        assert_eq!(peds.stats.cops_killed, 0);

        // Normal peds are still shoved aside below RUN_OVER_SPEED.
        let civ = peds.spawn_mission(100 << 16, 100 << 16, 2, 0).unwrap();
        let ni = peds.by_serial(civ).unwrap();
        let hits = peds.ram(100 << 16, 100 << 16, 0, 8, 5, 2, 1);
        assert!(hits.is_empty());
        assert!(!peds.p[ni].corpse);
    }

    #[test]
    fn stood_down_cops_keep_the_uniform_and_the_card_end_removes_them() {
        let mut peds = Peds::new(1, 8);
        assert!(peds.spawn_cop(100 << 16, 100 << 16, 2, 0));
        let a = peds.last_slot().unwrap();
        assert!(peds.spawn_cop(140 << 16, 100 << 16, 2, 0));
        let dead = peds.last_slot().unwrap();
        peds.p[dead].corpse = true;

        peds.clear_cops();
        assert!(!peds.p[a].cop);
        // Walking off now, but in the uniform's frames.
        assert!(peds.p[a].sprite_frame() >= frame::COP_SET);
        assert!(peds.p[dead].uniform);

        assert!(peds.spawn_cop(180 << 16, 100 << 16, 2, 0));
        let b = peds.last_slot().unwrap();
        peds.p[dead].cop = true;
        peds.remove_cops();
        assert!(!peds.p[b].alive);
        assert!(peds.p[a].alive, "a stood-down cop is not removed");
        assert!(peds.p[dead].alive && peds.p[dead].corpse);
    }
}
