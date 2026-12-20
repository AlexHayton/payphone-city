//! The seam between the mission VM (M7) and the rest of the simulation.
//!
//! AmiGTA1 runs its mission script against a table of about 80 callbacks
//! (`gta_script_world` in `gta_script.h`) and never touches the world
//! directly. This trait is that table. It starts with what exists in M3;
//! each milestone adds the methods for what it builds:
//!
//! | Milestone | AmiGTA1 callbacks                                                     |
//! |-----------|-----------------------------------------------------------------------|
//! | M3        | player position, on foot, `onscreen`, `map_type`, `map_face`           |
//! | M4        | `car_*`, `player_car*`, `driver_out`, `car_board`, trains, `door`      |
//! | M5        | `ped_*` (spawn, send to, board, remap, speed)                         |
//! | M6        | `score*`, `drop_wanted`, `explode`, bombs, `respray`, power-ups, arrest |
//! | M7        | `arrow*`, `car_on`, `crane_*`, `alarm`, `robbery`, frenzies, text, `level_end` |
//!
//! The M7 interpreter itself follows GTA8.EXE (`docs/MISSION_VM.md`), so the
//! methods it adds carry the original's routine beside AmiGTA1's name.

use crate::world::World;

/// What a script's ped type is after: `CHANGE_PED_TYPE`'s `p5`, or a
/// `PED` declaration's leader. Positions are the original's pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PedGoal {
    None,
    Player,
    /// A pedestrian the script made, by slot, and where he is.
    Ped {
        slot: usize,
        at: [i32; 3],
    },
    /// A car the script made, by serial, and where it is.
    Car {
        car: u64,
        at: [i32; 3],
    },
    /// A pedestrian not made yet, a car not made, or any other place.
    Point([i32; 3]),
}

pub enum DriverExit {
    OnFoot { slot: usize, serial: u64 },
    NoDriver,
    NoPedSlot,
}

/// The root player's view as GTA8.EXE keeps it in his record (0x3ba478), in
/// the original's pixels (64 to a block): what the arrow (0xff0e0) and
/// `GENERAL_ONSCREEN` (0xa583b) read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerView {
    /// His position, or his car's, 16.16 (0xcd9e0).
    pub at: (i32, i32),
    /// The view rectangle (+4, 0xcd760): left, right, top and bottom, whole
    /// pixels.
    pub rect: [i32; 4],
    /// The camera's depth (+0x30, 0x1cc1dc): 78 standing on the ground.
    pub depth: i32,
}

impl PlayerView {
    /// The rectangle round `centre` (whole pixels) for a camera at `depth`
    /// and `plane` (0x736d0): `(depth + 384) × 160 / plane` either side,
    /// three quarters of that above and below, no edge below 0. At rest,
    /// 520 by 390 pixels.
    pub fn rect_round(centre: (i32, i32), depth: i32, plane: i32) -> [i32; 4] {
        let half = (depth + 0x180) * 160 / plane.max(1);
        let tall = half * 3 / 4;
        let (cx, cy) = centre;
        [cx - half, cx + half, cy - tall, cy + tall].map(|e| e.max(0))
    }

    /// Is pixel `(x, y)` inside the rectangle, edges included?
    pub fn shows(&self, x: i32, y: i32) -> bool {
        let [l, r, t, b] = self.rect;
        (l..=r).contains(&x) && (t..=b).contains(&y)
    }
}

/// Where a mission's door stands (GTA8.EXE's door record +0x10 to +0x16):
/// its declared block, which edge of it the door is on, and the floor tile
/// laid under its row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DoorPlace {
    /// x, y and ppc-sim's layer.
    pub block: [i32; 3],
    /// The declared block's west (0), east (1), north (2) or south (3)
    /// edge.
    pub facing: u8,
    /// The lid laid on the three blocks under the door's row, one layer
    /// down, when not 0 (the third number; AmiGTA1 reads it so, and 0xe7e10
    /// lays it on those blocks).
    pub lid: u8,
}

impl DoorPlace {
    /// Blocks behind the door its doorway covers (0xe8900).
    const DOORWAY: i32 = 3;

    /// The block whose west edge (north edge, when the flag is set) holds
    /// the door, on the declared block's layer: the declared block itself
    /// for facings 0 and 2, the one east or south of it for 1 and 3.
    pub fn face(&self) -> (i32, i32, i32, bool) {
        let [x, y, z] = self.block;
        (
            x + i32::from(self.facing == 1),
            y + i32::from(self.facing == 3),
            z,
            self.facing >= 2,
        )
    }

    /// Is block `(bx, by)` in the doorway (0xe8900): the declared block or
    /// one of the three behind it, away from the door's edge?
    pub fn inside(&self, bx: i32, by: i32) -> bool {
        let [x, y, _] = self.block;
        let r = Self::DOORWAY;
        match self.facing {
            0 => by == y && (x..=x + r).contains(&bx),
            1 => by == y && (x - r..=x).contains(&bx),
            2 => bx == x && (y..=y + r).contains(&by),
            _ => bx == x && (y - r..=y).contains(&by),
        }
    }
}

pub trait ScriptWorld {
    /// The player's position: 16.16 world pixels and layer. In a car, the
    /// car's.
    fn player_pos(&self) -> (i32, i32, i32);

    /// Is the player on foot (not in a car, not getting in or out)?
    fn player_on_foot(&self) -> bool;

    /// The root player's view in the original's pixels.
    fn player_view(&self) -> PlayerView;

    /// The player's block as GTA8.EXE's trigger scan sees him (0xf3800), by
    /// his state (his record +0xb9). In a DOSBox-X probe
    /// (`tools/dosprobe/scripts/mission_incar.probe`) it was 0, in a car,
    /// only while he sat at the wheel with the door shut, and the car's
    /// block counts. It was 2, on foot, the rest of the time, getting in
    /// and out included, and his ped's block counts. The scan skips state
    /// 1, whose writers are not read. `None` while ppc-sim cannot place him.
    fn trigger_block(&self) -> Option<(i32, i32)>;

    /// The model of the car he is in (the scan's state 0), else `None`.
    /// A driver of model 47 sets off no `MPHONES` (0xf4075).
    fn trigger_car_model(&self) -> Option<u8>;

    /// Did he fire a gun this game frame? A punch is no shot. `GUN_TRIG`
    /// fires on it (DOSBox-X, docs/M6B_PROBES.md, GUN_TRIG).
    fn player_fired(&self) -> bool {
        false
    }

    /// His ped is in a car (its +0x66 is 7, `IS_PED_IN_CAR`'s test): in the
    /// probe, from when he sat down until he was out of it again, getting
    /// out included. The car's model.
    fn player_in_car(&self) -> Option<u8>;

    /// His health (0x7af40 for a `PLAYER`: his ped's +0x44), 100 full.
    fn player_health(&self) -> i32;

    /// The Busted card is active after the arrest completes.
    fn player_arrested(&self) -> bool;

    /// Pay the player `points` (GTA8.EXE's 0xca190 with `100, 100, 0`),
    /// times his multiplier.
    fn pay(&mut self, points: i32);
    fn score(&self) -> i64;
    fn inc_heads(&mut self, count: i32);
    /// `BANK_ROBBERY`: the heat and four heads
    /// ([`crate::score::Score::bank_robbery`]).
    fn bank_robbery(&mut self);
    fn drop_wanted_level(&mut self);
    fn add_life(&mut self);
    fn player_train(&self) -> Option<usize>;
    fn wreck_train(&mut self, train: usize);
    fn mission_done(&mut self, _label: i32) {}
    fn end_chapter(&mut self, _result: i32, _label: i32) {}

    /// `POWERUP_ON` (GTA8.EXE's 0xd7c10): a crate of `kind` holding
    /// `amount` on block `[bx, by, bz]`; a kill frenzy (14) stands loose,
    /// uncrated. False when none was made, which the original shrugs off.
    fn powerup_on(&mut self, block: [i32; 3], kind: i32, amount: i32) -> bool;

    /// `POWERUP_OFF` (0xd7fd0): the first crate or item on block `(bx, by)`
    /// taken away, whatever its state. False when there was none.
    fn powerup_off(&mut self, bx: i32, by: i32) -> bool;

    /// `IS_POWERUP_DONE`'s test (0xd8060): is a crate or item, opened or
    /// not, still on block `(bx, by)`?
    fn powerup_there(&self, bx: i32, by: i32) -> bool;

    /// Spawn a mission pedestrian at the declaration's original pixel coordinates.
    /// The slot is the script handle. The serial identifies this spawn during cleanup.
    fn ped_on(&mut self, pos: [i32; 3], turn: i32, remap: i32) -> Option<(usize, u64)>;
    fn ped_remove(&mut self, serial: u64);
    /// EXPL_PED at the live position of a pedestrian, or the player on foot.
    fn ped_explode(&mut self, serial: Option<u64>);
    fn ped_remap(&mut self, serial: u64, remap: i32);
    /// `CHANGE_PED_TYPE`, and a `PED` declaration's type: the mission
    /// pedestrian with this serial takes the script's type `ty`, after
    /// `goal` ([`crate::peds::Peds::change_type`]).
    fn ped_type(&mut self, serial: u64, ty: i32, goal: PedGoal);
    /// Seat type-2 pedestrians who reached their assigned cars. Each result
    /// identifies the vacated pool slot, the pedestrian and the vehicle.
    fn board_mission_drivers(&mut self) -> Vec<(usize, u64, u64)> {
        Vec::new()
    }
    /// `PED_BACK`'s walk: the mission pedestrian with this serial walks to
    /// `at`, in the original's whole pixels, keeping his type and his gun;
    /// at `pace` ([`crate::peds::Peds::set_speed`]), or his own with 0.
    fn ped_sendto(&mut self, serial: u64, at: [i32; 3], pace: i32);
    /// `WAIT_FOR_PED`'s test: is the mission pedestrian with this serial
    /// alive and within half a block of `at` (the original's whole pixels;
    /// z is not looked at)? AmiGTA1's `ped_at`.
    fn ped_at(&self, serial: u64, at: [i32; 3]) -> bool;
    /// `SET_PED_SPEED`: the pace the mission pedestrian with this serial
    /// walks at when sent somewhere (2 walks, 3 jogs, 4 runs).
    fn ped_speed(&mut self, serial: u64, speed: i32);
    /// `PED_WEAPON`: the gun the mission pedestrian with this serial
    /// fires, by the crates' numbering (1 pistol, 2 machine gun, 3 rocket,
    /// 4 flamethrower; 0 the gunmen's pistol), held to 0..=4 as AmiGTA1
    /// holds it.
    fn ped_weapon(&mut self, serial: u64, weapon: i32);
    /// `PED_POLICE`: dress the mission pedestrian with this serial in the
    /// police uniform without the police brain ([`crate::peds::Peds::set_uniform`]).
    fn ped_police(&mut self, serial: u64);
    /// Current position of a pedestrian slot in original 16.16 pixels.
    fn ped_pos(&self, slot: usize) -> Option<[i32; 3]>;
    /// `DESTROY`'s test: is the mission pedestrian with this serial dead
    /// (shot, run down, burnt) or gone (drowned, cleaned up)?
    fn ped_dead(&self, serial: u64) -> bool;
    /// `IS_GOAL_DEAD`'s `p4`: who dealt the mission pedestrian with this
    /// serial his death, when it was somebody's doing.
    fn ped_killer(&self, serial: u64) -> Option<crate::peds::Killer>;
    /// `IS_PED_STUNNED`'s test: is the mission pedestrian with this serial
    /// lying on the ground alive ([`crate::peds::Peds::stunned`])?
    fn ped_stunned(&self, serial: u64) -> bool;

    /// `PARKED_ON`'s car: model `model` standing at block `[bx, by, bz]`'s centre, turned
    /// `turn` (1024 steps anticlockwise from south: `0` south, `256` east, `512` north,
    /// `768` west). The map loader hands a parked car's rotation to the same routine in
    /// the same place, so the turn reads as the map's own cars' does. The car is the
    /// mission's: the fleet keeps it however far away he goes. Its handle, or `None` when
    /// none could be made (the style has no such model, or the fleet is full).
    fn car_on(&mut self, model: i32, block: [i32; 3], turn: i32) -> Option<u64>;

    /// `PARKED_PIXELS`: as `car_on`, at `at` in the original's pixels (64
    /// to a block) rather than a block's centre.
    fn car_on_pixels(&mut self, model: i32, at: [i32; 3], turn: i32) -> Option<u64> {
        self.car_on(model, at.map(|v| v >> 6), turn)
    }

    /// Spawn a parked mission car at original pixel coordinates with script
    /// paint (0 for the base colour, 1 through 12 for a style remap).
    fn car_on_pixels_with_paint(
        &mut self,
        model: i32,
        at: [i32; 3],
        turn: i32,
        _paint: i32,
    ) -> Option<u64> {
        self.car_on_pixels(model, at, turn)
    }

    /// Model of the traffic car if an NPC occupies its driver seat.
    fn driver_model(&self, car: u64) -> Option<u8>;
    /// Car `car`'s model wherever it is: standing, in traffic, being got
    /// into or driven. `None` once it is gone.
    fn car_model(&self, car: u64) -> Option<u8>;
    /// Has car `car` a back door, a second door in the style's car table?
    /// `PED_BACK` puts its passenger in through it (a taxi has one, a
    /// Bulldog none).
    fn car_back_door(&self, car: u64) -> bool;
    fn driver_out(&mut self, car: u64) -> DriverExit;

    /// Where car `car` is now, in the original's pixels, 16.16; while he
    /// gets into it or drives it, where it is with him. `None` once it is
    /// gone.
    fn car_pos(&self, car: u64) -> Option<(i32, i32)>;

    /// How whole car `car` is (0x7af40): 100 less its damage, and 0 once
    /// it is written off or gone.
    fn car_health(&self, car: u64) -> i32;

    /// `CARWAIT_TRIG`'s test (AmiGTA1's `car_still`): does the fleet's car
    /// with this handle stand still, parked, left, wrecked or stopped where
    /// it was sent? Not the car he drives or is getting into.
    fn car_still(&self, _car: u64) -> bool {
        false
    }

    /// `CARSTUCK_TRIG`'s extra test (AmiGTA1's `car_still` returning 2):
    /// does the fleet's car with this handle stand on a block with no road
    /// arrows?
    fn car_off_road(&self, _car: u64) -> bool {
        false
    }

    /// Car `car`'s length in the original's pixels, which `PARK` reads as
    /// the car's +0x36 (a long car needs more room); `None` once it is gone.
    fn car_length(&self, car: u64) -> Option<i32>;

    /// `PARK` takes over the car he drives and makes him get out and walk
    /// to `at` (the original's pixels), facing `turn` (1024 steps a turn,
    /// counter-clockwise from north): 0xcf850, whose walk is not read.
    /// False when he is not at the wheel.
    fn park_walk_out(&mut self, _at: (i32, i32), _turn: i32) -> bool {
        false
    }

    /// Car `car` is no longer the mission's (+0x12b -1).
    fn car_unmark(&mut self, _car: u64) {}

    /// `LOCK_DOOR` / `UNLOCK_DOOR`: car `car`'s doors locked or unlocked.
    /// The player's Enter beside a locked car does nothing.
    fn car_lock(&mut self, _car: u64, _locked: bool) {}

    /// `SET_NO_COLLIDE` / `SET_COLLIDE`: car `car` takes no damage, or takes
    /// it again. A ram, a bullet or a fire does it no harm; a burst,
    /// `EXPLODE_CAR` or a blast still wrecks it (AmiGTA1).
    fn car_invuln(&mut self, _car: u64, _on: bool) {}

    /// `HUNTON` / `HUNTOFF` / `MODEL_HUNT`: car `car`'s driver chases the
    /// player (mode 1), chases him to blow up beside him (3, the kamikaze),
    /// or stops and drives on as traffic (0). A wreck, or the car he
    /// drives, is left alone.
    fn car_hunt(&mut self, _car: u64, _mode: i32) {}

    /// `DUMMYON`: car `car` gets a driver and drives off as traffic,
    /// dropping any `SENDTO` destination. A wreck, or the car he drives,
    /// is left alone.
    fn car_dummy_on(&mut self, _car: u64) {}

    /// `CAR_ON`: a driver sits in car `car`, which stays where it stands
    /// until `DUMMYON`.
    fn car_driver_in(&mut self, _car: u64) {}

    /// `SENDTO`: car `car` drives itself by road to block `(bx, by)`,
    /// stops there and stays, its driver in it. A wreck, or the car he
    /// drives, is left alone.
    fn car_sendto(&mut self, _car: u64, _bx: i32, _by: i32) {}

    /// `EXPLODE_CAR`: car `car` blows up as any wrecked car does. A burnt-out
    /// wreck takes no more harm.
    fn car_explode(&mut self, _car: u64) {}

    /// `REMAP_CAR`: car `car` repainted to `paint`, the number `SPRAY` shops
    /// and `CHECK_CAR` use: 0 its own colours, 1 to 12 its style remaps.
    /// Any other number leaves it as it is.
    fn car_remap(&mut self, _car: u64, _paint: i32) {}

    /// Car `car` taken away (0x1eb60), if it is still there.
    fn car_remove(&mut self, _car: u64) {}

    /// `SETBOMB`: a bomb of kind `kind` in car `car` (1 armed by the
    /// player's fire, 2 a five-second fuse, 4 off at damage above 10,
    /// 6 off when the car slows down), or none for kind 0. Arming starts
    /// the car's damage again from 0.
    fn car_setbomb(&mut self, _car: u64, _kind: i32) {}

    /// `ARMEDMESS` / `DISARMMESS`: the `bomb_on` or `bomb_off` text.
    fn bomb_message(&mut self, _armed: bool) {}

    /// `FREEZE_ENTER` / `UNFREEZE_ENTER`: the Enter key does nothing while
    /// frozen, so he cannot leave the car he drives.
    fn freeze_enter(&mut self, _frozen: bool) {}

    /// `START_MODEL`: he drives a model car made where his own car stands,
    /// which waits for him there. False when not now (he is not driving,
    /// or a model car is out).
    fn model_start(&mut self) -> bool {
        false
    }

    /// The model car session as `DO_MODEL` reads it: out (`Alive`, its
    /// wreck watched included), gone off (`Dead`), or got out of
    /// (`Cancel`); `None` with no session.
    fn model_state(&self) -> Option<crate::world::ModelState> {
        None
    }

    /// `RETURN_CONTROL`: he has his own car back and the session is over.
    fn model_return(&mut self) {}

    /// The car he is in, by his state (record +0xb9 0, +0xbd the car): at
    /// the wheel with the door shut. `STEAL`'s test (0xee930) comes to the
    /// same: the car's driver is his ped, in it, and his ped's sprite
    /// (+0x17) is 0, which in the probe it was from when the door shut.
    /// `None` on foot, while he gets in or out, and while the door swings.
    fn player_car(&self) -> Option<u64>;
    /// The seated player's vehicle, including while the door swings.
    fn occupied_car(&self) -> Option<u64> {
        self.player_car()
    }
    fn export_bombed(&self, serial: u64) -> bool;
    fn export_mission_car(&self, serial: u64) -> bool;
    fn lift_export(&mut self, serial: u64, dock: usize) -> Option<crate::mission::crane::Cargo>;
    fn crane_message(&mut self, key: &str, price: Option<i32>);

    /// Zero-based mission paint index of the car at the wheel.
    fn player_car_colour(&self) -> Option<i32> {
        None
    }

    /// A door made in the map as its section loads (0xe7e10): the blocks
    /// it stands between flagged flat (0x69670 with 0x80), the face it
    /// replaces cleared (the renderer draws the door there), the floor tile
    /// under its row, and its wall, shut.
    fn door_build(&mut self, _door: &DoorPlace) {}

    /// A door's wall solid (shut, closing) or clear (opening, open).
    fn door_wall(&mut self, _door: &DoorPlace, _solid: bool) {}

    /// The declared block made field, for good, as the door opens (0x69450
    /// with 0x40).
    fn door_field(&mut self, _door: &DoorPlace) {}

    /// The garage door's sound at the door, as it comes to rest (0x15e20
    /// with 0x26).
    fn door_sound(&mut self, _door: &DoorPlace) {}

    /// Completion cue when the player takes the requested car.
    fn steal_sound(&mut self) {}

    /// A payphone's ring at its declared block (0xf1dd0, `snd::PHONE` / `0x1c`).
    fn phone_sound(&mut self, _block: [i32; 3]) {}

    /// One of the voice's lines ([`crate::audio::voice`]): the kill frenzy's
    /// "Kill frenzy!", "Frenzy passed!" and "Frenzy failed!".
    fn say_voice(&mut self, _line: u8) {}

    /// A kill frenzy's clock `which` (0 `KF_BRIEF_TIMED`'s, 1
    /// `KF_BRIEF_GENERAL`'s) := `frames` script frames, 25 a second shown;
    /// -1 takes it down. It counts down one a game frame and decides
    /// nothing.
    fn kf_clock(&mut self, _which: usize, _frames: i32) {}

    /// `STOP_FRENZY`: the endless weapon goes now, and the weapons he had
    /// before it come back.
    fn stop_endless(&mut self) {}

    /// Has a player reached the network game's points target (GTA8.EXE's
    /// 0xea550; the career's multiplayer target, `PLAYER_A.DAT` +0x009)?
    /// Never in a single-player game: in DOSBox-X neither that target cut to
    /// 5,000 nor `TARGET_SCORE` cut to 7,001 ended anything, and 3,300,006
    /// points with the script's own `SCORE_CHECK` blanked ended nothing
    /// either (docs/M6B_PROBES.md, TARGET_SCORE). Multiplayer is not ported,
    /// so the default says no.
    fn target_reached(&self) -> bool {
        false
    }

    /// `CHANGE_BLOCK`: block `(x, y, layer)`'s type word := the low 16 bits
    /// of `value`, its extra byte (`type_map_ext`) := bits 16 to 23; the
    /// faces are kept. Off the map, nothing happens.
    fn map_type(&mut self, _x: i32, _y: i32, _layer: i32, _value: u32) {}

    /// `CHANGE_TYPE`: block `(x, y, layer)`'s face `face` (0 W, 1 E, 2 N,
    /// 3 S, 4 lid) := tile `tile`; nothing else changes. Off the map, or a
    /// face past the lid, nothing happens.
    fn map_face(&mut self, _x: i32, _y: i32, _layer: i32, _face: u8, _tile: u8) {}

    /// `EXPLODE` / `PLAIN_EXPL_BUILDING` / `EXPL_NO_FIRE`: a blast on face
    /// `face` (0 W, 1 E, 2 N, 3 S) of block `(x, y)`, with two fires along
    /// the wall; `debris` (`EXPLODE`) leaves rubble there too. Not the
    /// player's blast. The map does not change.
    fn explode_block(&mut self, _x: i32, _y: i32, _face: i32, _debris: bool) {}
}

impl ScriptWorld for World {
    fn player_pos(&self) -> (i32, i32, i32) {
        (self.player.x, self.player.y, self.player.layer)
    }

    fn player_on_foot(&self) -> bool {
        self.doing == crate::world::Doing::OnFoot
    }

    /// The DOS camera's two settings come from ppc-sim's model of them
    /// ([`crate::view::SimCamera`]), which rests at 80 where GTA8.EXE has 78
    /// on foot (it takes his height off), so the rectangle is a pixel wider
    /// and the arrow stands a pixel further out.
    fn player_view(&self) -> PlayerView {
        let (x, y) = match self.in_car() {
            Some(d) => (d.veh.ox, d.veh.oy),
            None => (i64::from(self.player.x), i64::from(self.player.y)),
        };
        // ppc-sim's 16.16 pixels are half the original's.
        let (cx, cy) = self.view_centre();
        let centre = ((cx >> 15) as i32, (cy >> 15) as i32);
        let depth = self.camera.lens();
        PlayerView {
            at: ((x << 1) as i32, (y << 1) as i32),
            rect: PlayerView::rect_round(centre, depth, self.camera.plane()),
            depth,
        }
    }

    /// While he drives, the car's block, which is his too (he moves with it,
    /// the door swinging or not). `None` while he drowns, whose state is not
    /// read.
    fn trigger_block(&self) -> Option<(i32, i32)> {
        use crate::world::Doing;
        match self.doing {
            Doing::Driving => {
                let d = self.driven.as_ref()?;
                Some(((d.veh.ox >> 21) as i32, (d.veh.oy >> 21) as i32))
            }
            Doing::OnFoot
            | Doing::Vaulting(_)
            | Doing::Sliding(_)
            | Doing::Riding(_)
            | Doing::Entering(_)
            | Doing::Exiting(_) => Some((self.player.x >> 21, self.player.y >> 21)),
            Doing::Drowning(_) => None,
        }
    }

    fn player_fired(&self) -> bool {
        self.shot
    }

    fn trigger_car_model(&self) -> Option<u8> {
        self.at_wheel().map(|d| d.veh.model_id)
    }

    fn player_in_car(&self) -> Option<u8> {
        self.in_car().map(|d| d.veh.model_id)
    }

    fn player_health(&self) -> i32 {
        self.health.max(0)
    }

    fn player_arrested(&self) -> bool {
        self.bust_timer > 0 && self.card == crate::world::Card::Busted
    }

    fn end_chapter(&mut self, result: i32, label: i32) {
        self.chapter_result = Some(result);
        if result == 1 {
            self.completed_job = Some(label);
        }
    }
    fn mission_done(&mut self, label: i32) {
        self.score.multiplier = (self.score.multiplier + 1).min(99);
        self.completed_job = Some(label);
    }

    fn score(&self) -> i64 {
        self.score.score
    }

    fn add_life(&mut self) {
        // The original increments a byte, preserving 99 and the endless-lives value.
        let lives = self.lives as u8;
        if !matches!(lives, 99 | 255) {
            self.lives = i32::from(lives.wrapping_add(1));
        }
    }

    fn inc_heads(&mut self, count: i32) {
        if let Some(line) = self.score.inc_heads(count) {
            self.say(line);
        }
    }

    fn bank_robbery(&mut self) {
        let line = self.score.bank_robbery();
        self.say(line);
    }

    fn drop_wanted_level(&mut self) {
        if let Some(line) = self.score.clear_heat() {
            self.say(line);
        }
        self.traffic.cops_give_up();
        self.traffic.police_reset();
    }

    fn player_train(&self) -> Option<usize> {
        self.trains.rider
    }

    fn wreck_train(&mut self, train: usize) {
        if let Some(carriages) = self.trains.wreck_carriages(train) {
            self.finish_train_wreck(train, carriages);
        }
    }

    fn pay(&mut self, points: i32) {
        let award = self.score.add(i64::from(points));
        self.say(format!("score: mission +{award}"));
    }

    fn powerup_on(&mut self, block: [i32; 3], kind: i32, amount: i32) -> bool {
        let [bx, by, _] = block;
        let name = crate::pickups::kind_name(kind);
        match self.pickups.power_up(&self.map, block, kind, amount) {
            Some(i) => {
                let what = match self.pickups.p[i].state {
                    crate::pickups::PickupState::Loose => "loose",
                    _ => "crate",
                };
                self.say(format!(
                    "pickups: {what} {i} at ({bx},{by}) - kind {kind} ({name}), {amount}"
                ));
                true
            }
            None => {
                self.say(format!(
                    "pickups: no crate at ({bx},{by}) - kind {kind} ({name}): no ground or no record free"
                ));
                false
            }
        }
    }

    fn powerup_off(&mut self, bx: i32, by: i32) -> bool {
        let gone = self.pickups.take_off(bx, by);
        if gone {
            self.say(format!("pickups: taken away at ({bx},{by})"));
        }
        gone
    }

    fn powerup_there(&self, bx: i32, by: i32) -> bool {
        self.pickups.first_at(bx, by).is_some()
    }

    /// The file's height counts down from the map's top, and a pedestrian
    /// at 256 stands on the floor of the layer above it: the street,
    /// layer 2, where the player walks. GTA8.EXE's RAM has such a ped at
    /// 254 on the probe level's pavement, a column built as NYC's
    /// streets are (`ped_decls.probe`, docs/M6B_PROBES.md).
    fn ped_on(&mut self, [x, y, z]: [i32; 3], turn: i32, remap: i32) -> Option<(usize, u64)> {
        let layer = (crate::map::LAYERS - ((z + 63) >> 6)).clamp(0, crate::map::LAYERS - 1);
        let slot = self.peds.spawn_mission_slot(
            i64::from(x) << 15,
            i64::from(y) << 15,
            layer,
            turn / 4,
            remap,
        )?;
        Some((slot, self.peds.p[slot].serial))
    }

    fn ped_remap(&mut self, serial: u64, remap: i32) {
        self.peds.set_remap(serial, remap);
    }

    fn ped_type(&mut self, serial: u64, ty: i32, goal: PedGoal) {
        use crate::peds::Goal;
        let world = |[x, y, _]: [i32; 3]| (i64::from(x) << 15, i64::from(y) << 15);
        let goal = match goal {
            PedGoal::None => Goal::None,
            PedGoal::Player => Goal::Player,
            PedGoal::Ped { slot, at } => {
                let (x, y) = world(at);
                Goal::Ped { slot, x, y }
            }
            PedGoal::Car { car, at } => {
                let (x, y) = world(at);
                Goal::Car { serial: car, x, y }
            }
            PedGoal::Point(at) => {
                let (x, y) = world(at);
                Goal::Point { x, y }
            }
        };
        self.peds.change_type(serial, ty, goal);
    }

    fn ped_remove(&mut self, serial: u64) {
        self.peds.take_mission(serial);
    }

    fn board_mission_drivers(&mut self) -> Vec<(usize, u64, u64)> {
        use crate::peds::{Aim, mode};
        let mut boarded = Vec::new();
        for (&ped, aim) in &self.peds.aims {
            let Aim::Car(car) = *aim else { continue };
            if self.peds.script_types.get(&ped) != Some(&2) {
                continue;
            }
            let Some(c) = self.traffic.car_mut(car) else {
                continue;
            };
            if c.wrecked || c.driver || !c.abandoned {
                continue;
            }
            let Some(slot) = self.peds.by_serial(ped) else {
                continue;
            };
            let p = &self.peds.p[slot];
            // The DOS probe sees him seated 21 original pixels from the
            // centre. Allow 24 original pixels (12 simulation pixels).
            if p.layer == c.layer
                && matches!(p.mode, mode::SENDTO | mode::MISSION)
                && self.peds.at(ped, c.x, c.y, 12)
            {
                c.driver = true;
                boarded.push((slot, ped, car));
            }
        }
        for &(_, ped, _) in &boarded {
            self.peds.take_mission(ped);
        }
        boarded
    }

    fn ped_sendto(&mut self, serial: u64, [x, y, _]: [i32; 3], pace: i32) {
        if pace > 0 {
            self.peds.set_speed(serial, pace);
        }
        self.peds
            .mission_ai(serial, 2, i64::from(x) << 15, i64::from(y) << 15, false);
    }

    fn ped_at(&self, serial: u64, [x, y, _]: [i32; 3]) -> bool {
        // Half a block: 16 of the pool's pixels, 32 of the original's.
        self.peds
            .at(serial, i64::from(x) << 15, i64::from(y) << 15, 16)
    }

    fn ped_explode(&mut self, serial: Option<u64>) {
        let (x, y, layer) = match serial {
            Some(serial) => {
                let Some((x, y, layer, _)) = self.peds.find(serial) else {
                    return;
                };
                (x, y, layer)
            }
            None => (
                i64::from(self.player.x),
                i64::from(self.player.y),
                self.player.layer,
            ),
        };
        self.script_ped_blast(x, y, layer);
    }

    fn ped_speed(&mut self, serial: u64, speed: i32) {
        self.peds.set_speed(serial, speed);
    }

    fn ped_weapon(&mut self, serial: u64, weapon: i32) {
        self.peds.set_weapon(serial, weapon.clamp(0, 4) as u8);
    }

    fn ped_police(&mut self, serial: u64) {
        self.peds.set_uniform(serial);
    }

    fn ped_pos(&self, slot: usize) -> Option<[i32; 3]> {
        let p = self.peds.p.get(slot).filter(|p| p.alive)?;
        let ground = self.map.ground_z(p.x as i32, p.y as i32, p.layer);
        // 2 px above his floor, as GTA8.EXE keeps them: 254 on the street.
        let z = (crate::map::LAYERS * 64 - 2) << 16;
        Some([(p.x << 1) as i32, (p.y << 1) as i32, z - 2 * ground])
    }

    /// Mission peds never retire off screen, so a serial the pool no longer
    /// holds was killed or cleaned up. A shot ped counts from the bullet, as
    /// the ambulance's check does, and a drowning one from when he goes
    /// under: the original's `IS_GOAL_DEAD` found a `PED` placed in the
    /// water dead a second in (`ped_decls.probe`, docs/M6B_PROBES.md).
    fn ped_dead(&self, serial: u64) -> bool {
        self.peds.find(serial).is_none_or(|(.., dead)| dead) || self.peds.under_water(serial)
    }

    fn ped_killer(&self, serial: u64) -> Option<crate::peds::Killer> {
        self.peds.killers.get(&serial).copied()
    }

    fn ped_stunned(&self, serial: u64) -> bool {
        self.peds.stunned(serial)
    }

    /// The car stands on the block's lowest ground, as a crate does. The
    /// original first clears the place of the people and other cars in the
    /// way, and no object (measured), as here.
    fn car_on(&mut self, model: i32, block: [i32; 3], turn: i32) -> Option<u64> {
        let [bx, by, _] = block;
        let centre = |b| i64::from(ppc_fixed::fx::block_centre(b));
        self.mission_car_on(model, (centre(bx), centre(by)), turn, 0)
    }

    fn car_on_pixels(&mut self, model: i32, at: [i32; 3], turn: i32) -> Option<u64> {
        self.car_on_pixels_with_paint(model, at, turn, 0)
    }

    fn car_on_pixels_with_paint(
        &mut self,
        model: i32,
        [x, y, _]: [i32; 3],
        turn: i32,
        paint: i32,
    ) -> Option<u64> {
        // 64 original pixels per block, 32 in the simulation.
        self.mission_car_on(model, (i64::from(x) << 15, i64::from(y) << 15), turn, paint)
    }

    fn driver_model(&self, car: u64) -> Option<u8> {
        self.cars
            .get(self.traffic.driven_model(car)?)
            .map(|c| c.model)
    }

    fn car_model(&self, car: u64) -> Option<u8> {
        self.car_info(car).map(|c| c.model)
    }

    fn car_back_door(&self, car: u64) -> bool {
        self.car_info(car).is_some_and(|c| c.doors.len() >= 2)
    }

    fn driver_out(&mut self, serial: u64) -> DriverExit {
        let Some(car) = self.traffic.car_mut(serial) else {
            return DriverExit::NoDriver;
        };
        let side = self.cars.get(car.model).map_or(-1, crate::cars::door_side);
        let Some((x, y, layer, face, _)) = car.driver_exit_position(side) else {
            return DriverExit::NoDriver;
        };
        let Some(slot) = self.peds.spawn_mission_slot(x, y, layer, face, -1) else {
            return DriverExit::NoPedSlot;
        };
        car.stop_after_driver_exit();
        DriverExit::OnFoot {
            slot,
            serial: self.peds.p[slot].serial,
        }
    }

    fn car_pos(&self, car: u64) -> Option<(i32, i32)> {
        // ppc-sim's 16.16 pixels are half the original's.
        let orig = |x: i64, y: i64| Some(((x << 1) as i32, (y << 1) as i32));
        if let crate::world::Doing::Entering(e) = &self.doing
            && e.serial == car
        {
            return orig(e.car.x.into(), e.car.y.into());
        }
        if let Some(d) = self.driven.as_ref().filter(|d| d.serial == car) {
            return orig(d.veh.ox, d.veh.oy);
        }
        let (x, y, ..) = self.traffic.find_car(car)?;
        orig(x, y)
    }

    /// A car in the fleet with no driver (parked, left, a wreck), or with
    /// one and not moving (stopped where it was sent, or in a queue), as
    /// AmiGTA1's `car_still` reads its traffic. The car he drives or is
    /// getting into is not in the fleet.
    fn car_still(&self, car: u64) -> bool {
        let n = self.traffic.n;
        self.traffic.cars[..n]
            .iter()
            .find(|c| car != 0 && !c.done && c.serial == car)
            .is_some_and(|c| c.abandoned || c.speed == 0)
    }

    /// The nav grid has no arrows on the car's block, as AmiGTA1's
    /// `script_car_still` reads it.
    fn car_off_road(&self, car: u64) -> bool {
        let n = self.traffic.n;
        self.traffic.cars[..n]
            .iter()
            .find(|c| car != 0 && !c.done && c.serial == car)
            .is_some_and(|c| {
                let (bx, by) = c.block();
                crate::traffic::roads::nav_dirs(&self.map, bx, by, c.layer) == 0
            })
    }

    fn car_health(&self, car: u64) -> i32 {
        let damage = if let crate::world::Doing::Entering(e) = &self.doing
            && e.serial == car
        {
            Some(e.car.damage)
        } else if let Some(d) = self.driven.as_ref().filter(|d| d.serial == car) {
            Some(d.veh.damage)
        } else {
            let n = self.traffic.n;
            self.traffic.cars[..n]
                .iter()
                .find(|c| !c.done && c.serial == car)
                .map(|c| {
                    if c.wrecked {
                        crate::cars::WRECKED
                    } else {
                        c.damage
                    }
                })
        };
        damage.map_or(0, |d| (crate::cars::WRECKED - d).max(0))
    }

    fn player_car_colour(&self) -> Option<i32> {
        self.at_wheel()?.veh.remap.map(|r| i32::from(r) - 1)
    }

    fn player_car(&self) -> Option<u64> {
        self.at_wheel().map(|d| d.serial).filter(|&s| s != 0)
    }

    fn occupied_car(&self) -> Option<u64> {
        self.in_car().map(|car| car.serial).filter(|&s| s != 0)
    }

    fn export_bombed(&self, serial: u64) -> bool {
        self.bombs.iter().any(|b| b.serial == serial && b.kind != 0)
    }
    fn export_mission_car(&self, serial: u64) -> bool {
        self.driven
            .as_ref()
            .is_some_and(|d| d.serial == serial && d.mission)
    }
    fn lift_export(&mut self, serial: u64, dock: usize) -> Option<crate::mission::crane::Cargo> {
        let car = self.traffic.car_mut(serial)?;
        if car.driver || !car.abandoned {
            return None;
        }
        let info = self.cars.get(car.model)?;
        let cargo = crate::mission::crane::Cargo {
            model_index: car.model,
            model: info.model,
            remap: car.remap,
            angle: car.face + 128,
            damage: if car.wrecked { 100 } else { car.damage },
            value: *info.value.get(dock)?,
        };
        self.traffic.remove_car(serial).then_some(cargo)
    }
    fn crane_message(&mut self, key: &str, price: Option<i32>) {
        use crate::hud::{BriefKind, HudText};
        let text = match price {
            Some(value) => HudText::Price {
                key: key.into(),
                value,
            },
            None => HudText::key(key),
        };
        self.hud_brief(BriefKind::Talk, text);
    }
    fn car_length(&self, car: u64) -> Option<i32> {
        let model = if let crate::world::Doing::Entering(e) = &self.doing
            && e.serial == car
        {
            e.car.model
        } else if let Some(d) = self.driven.as_ref().filter(|d| d.serial == car) {
            d.veh.model
        } else {
            let n = self.traffic.n;
            self.traffic.cars[..n]
                .iter()
                .find(|c| !c.done && c.serial == car)?
                .model
        };
        self.cars.get(model).map(|c| i32::from(c.length))
    }

    /// ppc-sim has no walk for him to follow: the car is left where it
    /// stands, and he stands at `at` at once, on foot.
    fn park_walk_out(&mut self, (x, y): (i32, i32), turn: i32) -> bool {
        let Some(d) = self.at_wheel() else {
            return false;
        };
        let (face, layer) = (d.veh.angle(), d.layer);
        self.park_driven(face);
        let (mut p, _) = crate::player::Player::place(&self.map, x >> 6, y >> 6);
        // The original's pixels are twice ppc-sim's.
        p.x = x << 15;
        p.y = y << 15;
        p.layer = layer;
        // Its turns run counter-clockwise; ppc-sim's angle clockwise. The
        // script points at the door, so turn around to face away on exit.
        let door_heading = (-turn >> 2) & 255;
        p.angle = (door_heading + 128) & 255;
        self.camera.look_towards(self.view, door_heading);
        self.player = p;
        self.doing = crate::world::Doing::OnFoot;
        self.say(format!(
            "player: out of the car at ({},{}), facing {}",
            x >> 6,
            y >> 6,
            self.player.angle
        ));
        true
    }

    fn car_lock(&mut self, car: u64, locked: bool) {
        self.traffic.set_locked(car, locked);
    }

    fn car_invuln(&mut self, car: u64, on: bool) {
        self.traffic.set_invuln(car, on);
    }

    /// The car he drives or is getting into is not in the fleet, so it
    /// stays his.
    fn car_hunt(&mut self, car: u64, mode: i32) {
        let done = if mode > 0 {
            self.traffic.hunt(car, mode.min(i32::from(u8::MAX)) as u8)
        } else {
            self.traffic.stop_hunt(car)
        };
        if done {
            let what = match mode {
                0 => "stops hunting",
                3 => "hunts the player, kamikaze",
                _ => "hunts the player",
            };
            self.say(format!("car: {car} {what}"));
        } else {
            self.say(format!("car: HUNT {car} is a wreck or not in the fleet"));
        }
    }

    /// The car he drives or is getting into is not in the fleet, so
    /// `dummy_on` finds nothing to wake: it stays his.
    fn car_dummy_on(&mut self, car: u64) {
        if self.traffic.dummy_on(&self.map, car) {
            self.say(format!("car: {car} driven off as traffic"));
        } else {
            self.say(format!("car: DUMMYON {car} is a wreck or not in the fleet"));
        }
    }

    /// Parked with its driver in it, as a car `SENDTO` brought to its
    /// place stands: still, and taken from him if the player jacks it.
    fn car_driver_in(&mut self, car: u64) {
        self.traffic.set_driver(car, true);
    }

    /// The car he drives or is getting into is not in the fleet, so it
    /// stays his. `send_to` snaps a block off the road to the nearest one
    /// a car can reach, and stops the car within a block of it.
    fn car_sendto(&mut self, car: u64, bx: i32, by: i32) {
        let sendable = self.traffic.car_mut(car).is_some_and(|c| !c.wrecked);
        if sendable && self.traffic.send_to(&self.map, car, bx, by) {
            self.say(format!("car: {car} sent to ({bx},{by})"));
        } else {
            self.say(format!("car: SENDTO {car} is a wreck or not in the fleet"));
        }
    }

    /// The owner's call (docs/M6B_PROBES.md, EXPLODE_CAR): it goes up as
    /// any wrecked car does. The car he drives goes up as a bomb in it does:
    /// a write-off with its fuse at 1, which `burn` blows up this tick,
    /// throwing him clear into its blast. While he gets out it is still his;
    /// the damage goes back to the fleet with it, and the fleet's sweep
    /// blows it up. A car he is getting into is a write-off once he is in.
    /// Any other car is written off in the fleet, and the sweep blows it up
    /// on the next game frame. A wreck is left alone. Nobody is paid for it:
    /// the player did not cause it.
    fn car_explode(&mut self, car: u64) {
        if car == 0 {
            return;
        }
        if let Some(d) = self.driven.as_mut().filter(|d| d.serial == car) {
            if d.veh.damage < crate::cars::WRECKED {
                d.veh.damage = crate::cars::WRECKED;
                if self.doing == crate::world::Doing::Driving {
                    d.veh.fuse = 1;
                }
                self.say(format!("car: {car} blown up with the player in it"));
            }
            return;
        }
        if let crate::world::Doing::Entering(e) = &mut self.doing
            && e.serial == car
        {
            if !e.car.wrecked && e.car.damage < crate::cars::WRECKED {
                e.car.damage = crate::cars::WRECKED;
                self.say(format!("car: {car} written off as the player gets in"));
            }
            return;
        }
        if self
            .traffic
            .find_car(car)
            .is_some_and(|(.., wrecked)| !wrecked)
            && self.traffic.write_off(car)
        {
            self.say(format!("car: {car} written off - it goes up"));
        }
    }

    /// Wherever the car is: at his wheel, being got into, or in the fleet,
    /// each keeping the paint its own way.
    fn car_remap(&mut self, car: u64, paint: i32) {
        if car == 0 || !(0..=ppc_formats::style::CAR_REMAPS as i32).contains(&paint) {
            return;
        }
        let paint = paint as u8;
        if let Some(d) = self.driven.as_mut().filter(|d| d.serial == car) {
            d.veh.remap = (paint > 0).then_some(paint);
        } else if let crate::world::Doing::Entering(e) = &mut self.doing
            && e.serial == car
        {
            e.car.remap = paint;
        } else if let Some(c) = self.traffic.car_mut(car) {
            c.remap = i32::from(paint) - 1;
        } else {
            return;
        }
        self.say(format!("car: {car} repainted {paint}"));
    }

    /// AmiGTA1's `script_setbomb`: the car's own slot, else the first free
    /// one of the four, else nothing; kind 0 empties it. The fuse is set
    /// for every kind (0x7d at 25 Hz), though only kind 2 burns it. Arming
    /// zeroes the car's damage (`car+0xf7`), wherever the car is: at his
    /// wheel, being got into, or in the fleet.
    fn car_setbomb(&mut self, car: u64, kind: i32) {
        if car == 0 {
            return;
        }
        let slot = self
            .bombs
            .iter()
            .position(|b| b.kind != 0 && b.serial == car)
            .or_else(|| self.bombs.iter().position(|b| b.kind == 0));
        let Some(slot) = slot else {
            self.say(format!("car: SETBOMB {car} - no bomb slot free"));
            return;
        };
        if kind == 0 {
            self.bombs[slot] = crate::world::CarBomb::default();
            self.say(format!("car: bomb in {car} disarmed"));
            return;
        }
        self.bombs[slot] = crate::world::CarBomb {
            serial: car,
            kind,
            fuse: 250,
            script: true,
        };
        if let Some(d) = self.driven.as_mut().filter(|d| d.serial == car) {
            d.veh.damage = 0;
        } else if let crate::world::Doing::Entering(e) = &mut self.doing
            && e.serial == car
        {
            e.car.damage = 0;
        } else if let Some(c) = self.traffic.car_mut(car) {
            c.damage = 0;
        }
        self.say(format!("car: bomb kind {kind} fitted to {car}"));
    }

    fn model_start(&mut self) -> bool {
        self.start_model_car()
    }

    fn model_state(&self) -> Option<crate::world::ModelState> {
        self.model_car_state()
    }

    fn model_return(&mut self) {
        self.return_control();
    }

    fn freeze_enter(&mut self, frozen: bool) {
        self.enter_frozen = frozen;
        let what = if frozen { "frozen" } else { "free" };
        self.say(format!("player: Enter {what}"));
    }

    /// AmiGTA1 shows the named text on the big card (`named_text`).
    fn bomb_message(&mut self, armed: bool) {
        let key = if armed { "bomb_on" } else { "bomb_off" };
        self.hud_big(crate::hud::HudText::key(key));
        self.say(format!("car: message {key}"));
    }

    fn car_unmark(&mut self, car: u64) {
        self.traffic.set_locked(car, false);
        self.traffic.set_mission(car, false);
        if let crate::world::Doing::Entering(e) = &mut self.doing
            && e.serial == car
        {
            e.mission = false;
        }
        if let Some(d) = self.driven.as_mut().filter(|d| d.serial == car) {
            d.mission = false;
        }
    }

    fn car_remove(&mut self, car: u64) {
        if self.traffic.remove_car(car) {
            self.say(format!("car: {car} taken away"));
        }
    }

    /// The faces the original sets to the door's animated tile are left
    /// empty here: the renderer draws the door on that edge from
    /// [`crate::mission::Door`]'s frame.
    fn door_build(&mut self, door: &DoorPlace) {
        use ppc_formats::cmp::Face;
        let [x, y, z] = door.block;
        let flat = |b: &mut ppc_formats::cmp::Block| b.type_map |= FLAT;
        match door.facing {
            0 => self.edit_block(x, y, z, |b| {
                flat(b);
                b.faces[Face::East as usize] = 0;
            }),
            1 => {
                self.edit_block(x, y, z, |b| {
                    flat(b);
                    b.faces[Face::East as usize] = 0;
                });
                self.edit_block(x + 1, y, z, |b| {
                    flat(b);
                    b.faces[Face::West as usize] = 0;
                });
            }
            2 => self.edit_block(x, y, z, |b| {
                flat(b);
                b.faces[Face::South as usize] = 0;
            }),
            _ => {
                self.edit_block(x, y, z, |b| {
                    flat(b);
                    b.faces[Face::South as usize] = 0;
                });
                self.edit_block(x, y + 1, z, |b| {
                    flat(b);
                    b.faces[Face::North as usize] = 0;
                });
            }
        }
        if door.lid != 0 && z > 0 {
            for k in -1..=1 {
                let (bx, by) = if door.facing >= 2 {
                    (x + k, y)
                } else {
                    (x, y + k)
                };
                self.edit_block(bx, by, z - 1, |b| b.faces[Face::Lid as usize] = door.lid);
            }
        }
        self.door_wall(door, true);
    }

    fn door_wall(&mut self, door: &DoorPlace, solid: bool) {
        let (x, y, z, north) = door.face();
        self.map.set_door_wall(x, y, z, north, solid);
    }

    fn door_field(&mut self, door: &DoorPlace) {
        let [x, y, z] = door.block;
        self.edit_block(x, y, z, |b| b.type_map = (b.type_map & !0x70) | FIELD);
    }

    fn door_sound(&mut self, door: &DoorPlace) {
        let (x, y, z, _) = door.face();
        let centre = |b: i32| (b * 32 + 16) << 16;
        self.emit_sfx(crate::audio::snd::GARAGE_DOOR, centre(x), centre(y), z);
    }

    fn steal_sound(&mut self) {
        self.emit_voice(crate::audio::voice::POWERUP_DONE, None, true);
    }

    fn phone_sound(&mut self, block: [i32; 3]) {
        let [x, y, z] = block;
        let centre = |b: i32| (b * 32 + 16) << 16;
        let layer = self
            .map
            .stand_layer(x, y)
            .unwrap_or(crate::map::LAYERS - 1 - z);
        self.emit_sfx(crate::audio::snd::PHONE, centre(x), centre(y), layer);
    }

    fn say_voice(&mut self, line: u8) {
        // Logged so the scripts in tools/scripts can check what was said.
        self.say(format!("audio: voice {line} said"));
        self.emit_voice(line, None, true);
    }

    fn kf_clock(&mut self, which: usize, frames: i32) {
        let Some(clock) = self.kf_clock.get_mut(which) else {
            return;
        };
        *clock = frames.max(-1);
        // The timed clock is the tank's frenzy too: its cannon is loaded.
        if which == 0 && frames >= 0 {
            self.cannon.load();
        }
    }

    fn stop_endless(&mut self) {
        if let Some(w) = self.arms.stop_endless() {
            self.say(format!(
                "player: STOP_FRENZY - endless weapon ended -> weapon {w}"
            ));
        }
    }

    fn map_type(&mut self, x: i32, y: i32, layer: i32, value: u32) {
        // Measured (`change_block.probe`): 0x20030 gave type 0x0030 and
        // extra byte 0x02, so a stock value (16 bits) clears the byte.
        self.edit_block(x, y, layer, |b| {
            b.type_map = value as u16;
            b.type_map_ext = (value >> 16) as u8;
        });
    }

    fn map_face(&mut self, x: i32, y: i32, layer: i32, face: u8, tile: u8) {
        if usize::from(face) < 5 {
            self.edit_block(x, y, layer, |b| b.faces[usize::from(face)] = tile);
        }
    }

    fn explode_block(&mut self, x: i32, y: i32, face: i32, debris: bool) {
        let (bx, by, z) = self.script_blast(x, y, face, debris);
        self.say(format!(
            "mission: block ({x},{y}) face {face} blown up at ({},{}) layer {z}{}",
            bx >> 16,
            by >> 16,
            if debris { ", rubble" } else { "" }
        ));
    }
}

/// A block's flat bit (the type word's 0x80).
const FLAT: u16 = 0x80;
/// The field ground type, in the type word's bits 4 to 6.
const FIELD: u16 = 0x40;

impl World {
    /// The mission's car of model `model` at `(x, y)` in ppc-sim’s 16.16 pixels,
    /// on the lowest ground of that block (`car_on`, `car_on_pixels`).
    fn mission_car_on(
        &mut self,
        model: i32,
        (x, y): (i64, i64),
        turn: i32,
        paint: i32,
    ) -> Option<u64> {
        let shift = ppc_fixed::fx::FP + ppc_fixed::fx::BLOCK_SHIFT;
        let (bx, by) = ((x >> shift) as i32, (y >> shift) as i32);
        let Some(rec) = self.cars.iter().position(|c| i32::from(c.model) == model) else {
            self.say(format!(
                "car: the mission wants model {model}, which this style lacks"
            ));
            return None;
        };
        let layer = self.map.stand_layer(bx, by).unwrap_or(0);
        let face = crate::cars::angle_from_1024(turn);
        let remap = if (1..=ppc_formats::style::CAR_REMAPS as i32).contains(&paint) {
            paint - 1
        } else {
            -1
        };
        // The original clears the place of people and cars first.
        let hl = i64::from(crate::traffic::half_len(&self.cars[rec]));
        self.peds.clear_spot(x, y, layer, hl);
        self.traffic.clear_spot(&self.cars, rec, x, y, face, layer);
        let Some(car) = self
            .traffic
            .abandon(&self.cars, rec, x, y, face, layer, remap, 0)
        else {
            self.say(format!(
                "car: no room in the fleet for the mission's model {model}"
            ));
            return None;
        };
        self.traffic.set_mission(car, true);
        self.say(format!(
            "car: the mission's model {model} parked at ({bx},{by}) facing {face}"
        ));
        Some(car)
    }

    /// Change the block at `(x, y, z)`: an empty one where there is none.
    fn edit_block(&mut self, x: i32, y: i32, z: i32, f: impl FnOnce(&mut ppc_formats::cmp::Block)) {
        let mut b = self.map.block(x, y, z).copied().unwrap_or_default();
        f(&mut b);
        self.map.set_block(x, y, z, b);
    }
    /// Car `car`'s entry in the style's car table, wherever the car is.
    fn car_info(&self, car: u64) -> Option<&ppc_formats::style::CarInfo> {
        if let crate::world::Doing::Entering(e) = &self.doing
            && e.serial == car
        {
            return self.cars.get(e.car.model);
        }
        if let Some(d) = self.driven.as_ref().filter(|d| d.serial == car) {
            return self.cars.iter().find(|c| c.model == d.veh.model_id);
        }
        let n = self.traffic.n;
        let c = self.traffic.cars[..n]
            .iter()
            .find(|c| car != 0 && !c.done && c.serial == car)?;
        self.cars.get(c.model)
    }

    /// His car while he sits at its wheel with the door shut: GTA8.EXE's
    /// player state 0.
    fn at_wheel(&self) -> Option<&crate::cars::Driven> {
        self.driven
            .as_ref()
            .filter(|d| self.doing == crate::world::Doing::Driving && d.door_tick < 0)
    }
}
