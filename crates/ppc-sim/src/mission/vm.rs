//! The mission script interpreter (`docs/MISSION_VM.md`).
//!
//! Sources:
//! - [AmiGTA1](https://github.com/angree/AmiGTA1) (MIT; `native/gta_script.c`
//!   and `native/gta_script_run.c`) is the primary guide to what each command
//!   is for and how the world serves it.
//! - [Carnage3D](https://github.com/codenamecpp/carnage3d) (`docs/ped.txt`)
//!   documents the script's ped types and guard rules.
//! - Interoperability behavior for user-supplied 1997 `MISSION.INI` scripts is
//!   specified in `docs/MISSION_VM.md` and verified via black-box DOSBox-X
//!   probes and RAM dumps.
//!
//! The shape of it:
//!
//! - **The frame.** The script runs once a game frame (23.333 Hz): the
//!   trigger scan first, then slots 0 to 31 in order, one command each.
//!   After every command the points target is checked; once a player has
//!   reached it, every process ends.
//! - **Processes.** 32 slots. Slots 0 to 3 are the players' own: the
//!   loader starts each player's at command 0 (`0 DONOWT` in every section
//!   of GTA's, so it idles there). A new process takes the first free slot
//!   from 4. Each keeps the command it is
//!   on (an index), its state (1 when it has just arrived there), the
//!   trigger that started it, its parent (the root of the chain is the
//!   player, who is paid) and its keep class (`RESET` spares 1 and 2).
//! - **Moving on.** `p2` on success, `p3` on failure: 0 is the next command,
//!   -1 ends the process and re-arms its trigger, any other negative frees
//!   the slot, and anything else is a label, looked up in a table that is
//!   never cleared: a label the section lacks lands on command 0, which is
//!   `DONOWT` in every section, and the process idles there.
//! - **Pay.** Most commands pay `p5` on their success path (each case says).
//! - **Triggers.** Records made by the declarations in file order, all born
//!   armed. The scan fires an armed one whose block range holds the player.
//!
//! What ppc-sim cannot do yet it does not pretend to: a command not ported
//! (or a use of one ppc-sim cannot serve yet) is logged once with its
//! section and line, and the process waits on it. It never takes the
//! command's success path. An unknown command name halts execution in the 1997
//! game (error -182); here it waits the same way, logged.
//!
//! Safety bounds: out-of-range trigger indices, full process tables, or
//! exhausted `KICKSTART` records are logged cleanly instead of writing out of
//! bounds.

use std::collections::{BTreeMap, BTreeSet};

use ppc_formats::mission::Section;

use super::{DeclKind, LondonOp, Op};
use crate::hash::StateHasher;
use crate::hud::BriefKind;
use crate::peds::Killer;
use crate::script_world::{DoorPlace, DriverExit, PedGoal, ScriptWorld};
use crate::world::ModelState;

/// Process slots.
pub const SLOTS: usize = 32;
/// The first slot a process can take: 0 to 3 are the players'.
pub const FIRST_SCRIPT_SLOT: usize = 4;
/// Trigger records, at most (the original refuses a higher index).
pub const MAX_TRIGGERS: usize = 210;
/// Stored record width. NEXT_KICK and KILL_SPEC_PROC address the first four entries.
const KICK_SLOTS: usize = 5;
const SELECTABLE_CHILDREN: usize = 4;
/// The player whose processes these are. Single player only.
const PLAYER_SLOT: i32 = 0;
/// Door records, at most (the original keeps 64 of them).
pub const MAX_DOORS: usize = 64;

/// The trigger types the scan fires (a trigger record's type).
const TYPE_TRIGGER: u8 = 4;
const TYPE_CARTRIGGER: u8 = 9;
const TYPE_DUM_MISSION_TRIG: u8 = 14;
const TYPE_CORRECT_MOD_TRIG: u8 = 15;
const TYPE_CORRECT_CAR_TRIG: u8 = 16;
const TYPE_CARDESTROY_TRIG: u8 = 28;
const TYPE_MPHONES: u8 = 12;
const TYPE_PHONE_TOGG: u8 = 13;
const TYPE_DAMAGE_TRIG: u8 = 25;
const TYPE_GUN_TRIG: u8 = 26;
const TYPE_GUN_SCREEN_TRIG: u8 = 27;
/// `CARWAIT_TRIG`'s record. The original's loader gives it the type of the
/// declaration it watches (`docs/MISSION_VM.md`, "Triggers"), which is not
/// decoded; ppc-sim gives it a type of its own.
const TYPE_CARWAIT_TRIG: u8 = 0xff;
/// A `CARWAIT_TRIG` fires on the frame after its car has stood still on
/// screen for this many (AmiGTA1's `watch_tick`: more than 64). DOSBox-X
/// fired one 2.5 to 3 s after its car stopped, 59 to 70 frames at 23.333 Hz
/// (docs/M6B_PROBES.md, CARWAIT_TRIG).
const CARWAIT_FRAMES: u32 = 64;
/// `CARSTUCK_TRIG`: `CARWAIT_TRIG`'s count, off the road only. DOSBox-X
/// counted to 65 at record +0x17 and fired (docs/M6B_PROBES.md,
/// CARSTUCK_TRIG).
const TYPE_CARSTUCK_TRIG: u8 = 32;
const TYPE_ALT_DAMAGE_TRIG: u8 = 33;
const TYPE_MOVING_TRIG_HIRED: u8 = 22;
/// Plays as `MOVING_TRIG_HIRED` frame for frame with the stock third
/// number (docs/M6B_PROBES.md, MOVING_TRIG).
const TYPE_MOVING_TRIG: u8 = 11;
const TYPE_CARBOMB_TRIG: u8 = 24;
/// Fires when the man its third number names comes within its radius.
const TYPE_DUM_PED_BLOCK_TRIG: u8 = 21;
/// Fires when the man its second number names sits in the car its third
/// number names.
const TYPE_PEDCAR_TRIG: u8 = 30;
/// `HELL_ON`'s car: the original makes this model (a bike) whatever its
/// `FUTURECAR` says (AmiGTA1's `GTA_HELL_MODEL`).
const HELL_MODEL: i32 = 3;

/// The model `MODEL_HUNT` makes its hunters of, whatever their `FUTURECAR`
/// says: the radio-controlled model car (AmiGTA1's `GTA_CMD_MODEL_HUNT`).
const HUNT_MODEL: i32 = crate::world::MODEL_CAR as i32;

/// The bomb `MODEL_HUNT` fits each hunter: kind 3, which goes off when he
/// gets in (AmiGTA1).
const HUNT_BOMB: i32 = 3;

/// `MODEL_HUNT`'s hunt mode: the kamikaze, which blows up beside him.
const HUNT_KAMIKAZE: i32 = 3;

/// The most hunters one `MODEL_HUNT` keeps watch over: its process state
/// keeps one bit for each beside its own (stock uses make at most 4).
const HUNT_WATCHED: i32 = 14;
/// `GOTO_DROPOFF` looks for him once every this many frames, and its `p4`
/// counts in them: 56 is 19 seconds (DOSBox-X, docs/M6B_PROBES.md, bag
/// throw).
const DROPOFF_EVERY: i16 = 8;
/// He reaches a drop-off within this many of the original's pixels of it
/// on both axes, edge included (AmiGTA1; DOSBox-X: half a block off is out).
const DROPOFF_REACH: i32 = 16;
/// A drop-off stands this many of the original's pixels east and south of
/// its `FUTURE`'s: half a block. The stock ones, written at block corners,
/// stand at a block's centre (DOSBox-X, docs/M6B_PROBES.md, bag throw).
const DROP_OFFSET: i32 = 32;
/// The red arrow's colours: the ped remap table the original gives player
/// 2's arrow (AmiGTA1).
pub const RED_ARROW_TABLE: u8 = 3;
/// A player driving this model sets off no `MPHONES`.
const MPHONES_IGNORES_MODEL: u8 = 47;
/// A `PHONE_TOGG` re-arms its phone once the player is outside this many
/// blocks of it, but inside its own radius.
const PHONE_TOGG_INNER: i32 = 3;
/// `MPHONE` gives up when the player is more than this many blocks from its
/// first phone.
const MPHONE_REACH: i32 = 15;
/// He answers a phone within this many of the original's pixels of it, on
/// either axis, exclusive.
const ANSWER_REACH_PX: i32 = 16;
/// `MPHONE`'s ring count, in its own p4: set at the start, counted down a
/// frame, a ring at 0 and another at -10, then set again.
const RING_START: i32 = 25;
const RING_SECOND: i32 = -10;
/// After he answers, no phone rings or answers for this many frames (the
/// timed event `PhoneLockOver`).
const PHONE_LOCK_FRAMES: u32 = 250;
/// `STARTUP`'s timed event: sound 0, this many frames on.
const STARTUP_SOUND_FRAMES: u32 = 10;
/// How far [`Vm::frenzy_line`] follows a trigger's line looking for its
/// `KF_PROCESS` (the stock lines reach it in two or three).
const FRENZY_LINE_STEPS: usize = 16;
/// The frenzy's clocks count script frames, 25 to a second shown (DOSBox-X:
/// one second shown every 1067 ms at 23.333 frames a second).
pub const KF_FRAMES_PER_SECOND: i32 = 25;
/// The `POWERUP` kind whose `IS_POWERUP_DONE` speaks when it takes `p3`.
const KIND_15_POWERUP: i32 = 15;
/// The big cards that are also spoken, and their `VOCALCOM` line (AmiGTA1's
/// `big_show`): 2501 `MISSION FAILED!`, 2500 `MISSION COMPLETE!` and 2504
/// `FRENZY FAILED!`.
const SPOKEN_CARDS: [(i32, u8); 3] = [
    (2501, crate::audio::voice::MISSION_FAILED),
    (2500, crate::audio::voice::MISSION_COMPLETE),
    (2504, crate::audio::voice::FRENZY_FAILED),
];

/// A trigger record's state (record +0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
#[derive(serde::Serialize, serde::Deserialize)]
pub enum TriggerState {
    /// Firing: the scan's state between armed and started.
    Firing = 0,
    Armed = 1,
    /// An armed trigger with a delay waits here (delays not ported).
    Waiting = 2,
    Started = 3,
    Disabled = 4,
}

/// A trigger record (one per `TRIGGER`-like declaration, made armed as the section loads).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Trigger {
    pub state: TriggerState,
    /// The trigger type, 0 to 33 (`trigger_type`). `TRIGGER` makes 4.
    pub kind: u8,
    /// The line it starts (+8).
    pub line: i32,
    /// +0xc: -1, or for some types the third number.
    pub arg: i32,
    /// The block (+0x10 to +0x12, bytes).
    pub block: [i32; 3],
    /// Blocks either way (+0x13).
    pub radius: i32,
    /// +0x17: an armed trigger with a delay waits first.
    pub delay: i32,
    /// The process ended when it fires (+0x1b, `SET_KILLTRIG`), or -1.
    pub kill: i32,
    /// The declaration's flag (+0x1c).
    pub flag: u8,
    /// The declaration that made it.
    pub decl: usize,
}

/// A door's state (its record +4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
#[derive(serde::Serialize, serde::Deserialize)]
pub enum DoorState {
    Open = 0,
    Shut = 1,
    Opening = 2,
    Closing = 3,
}

/// A door record (one per `DOOR` or gate declaration, made as the
/// section loads), with its block animation. The scan's door pass
/// opens it for a player in a car and
/// closes it behind him (`docs/MISSION_VM.md`, "Doors"); the world makes
/// it in the map ([`ScriptWorld::door_build`]) and the renderer draws its
/// frame.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Door {
    pub state: DoorState,
    /// Turned on by `DOOR_ON` or `ENABLE`, so it can open (the record's +8, 0 when on).
    /// Every door loads off.
    pub on: bool,
    /// The declaration's flag (+0x26). `RESET` shuts and turns off the doors
    /// without one.
    pub flag: u8,
    /// The declaration that made it.
    pub decl: usize,
    /// Where it stands, and the floor under its row.
    pub place: DoorPlace,
    /// The style's aux tile of its first frame.
    pub first: u8,
    /// Frame offset from the shut position.
    pub frame: u8,
    /// Its animation while it runs: opening or closing, and the step.
    pub anim: Option<DoorAnim>,
}

/// A door's animation running (forwards to open, backwards to shut): a
/// step every [`DOOR_FRAME_DELAY`] game frames; on reaching the last of
/// its declared frames, the door is open or shut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DoorAnim {
    pub opening: bool,
    /// Which frame of the run it shows, from 0.
    pub step: u8,
    /// Game frames on this step.
    pub count: u8,
}

/// `DO_MODEL` takes p2 this many frames after the car it watches is
/// written off (AmiGTA1's count past 99).
const MODEL_TARGET_WAIT: u16 = 101;

/// A door's frames: the loader gives every door 8.
const DOOR_FRAMES: u8 = 8;

/// Game frames on each of them.
const DOOR_FRAME_DELAY: u8 = 15;
/// A `DOOR` opens for a player within this many blocks of its own on both
/// axes.
const DOOR_RADIUS: i32 = 2;
/// Blocks past a garage door's radius where the view starts to ease in on it.
pub const GARAGE_CAMERA_REACH: i32 = 2;
/// Blocks past a garage door's radius where its road guide shows.
pub const GARAGE_GUIDE_REACH: i32 = 2;
/// The guide's chevrons: how many, and the gap between them and from the
/// door's mouth to the first, in simulation pixels (32 to a block).
pub const GARAGE_GUIDE_COUNT: i64 = 4;
pub const GARAGE_GUIDE_GAP: i64 = 16;

/// The guide up to a garage: see [`Vm::garage_guide`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GarageGuide {
    pub at: (i64, i64),
    pub out: (i32, i32),
    pub turn: i32,
}

/// How near a `PED_BACK` walker comes to his car's centre before he gets in,
/// in the original's pixels: the DOS original's took his mode 6 (in) 22 pixels from
/// the taxi's, at its back door (`ped_back.probe`, docs/M6B_PROBES.md).
const BOARD_REACH: i32 = 24;
/// His pace there: 1.5 blocks a second, the nearest to the 1.4 the DOS original's
/// made (`ped_back.probe`).
const BOARD_PACE: i32 = 3;

/// A phone (object 0x28 in the style's object list, one for each `TELEPHONE`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Phone {
    /// The declaration's block: the phone stands at its centre.
    pub block: [i32; 3],
    /// Its facing: the declaration's second number, 1024 steps a turn.
    pub turn: i32,
    /// The phone object's animation frame: 0 as made,
    /// 3 when it starts ringing, 2 and 3 in turn at each ring,
    /// and 1 once it stops.
    pub frame: u8,
}

/// An active mission payphone bank (`MPHONES` trigger) with unanswered phones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhoneBank {
    /// Block coordinates `(x, y)` of the `MPHONES` trigger.
    pub block: [i32; 2],
    /// Number of unanswered `TELEPHONE` declarations remaining in this bank.
    pub remaining: usize,
}

/// An event on the game's timed queue (it runs
/// the ones due once a frame, before the script). Only the ones the ported
/// commands schedule are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Event {
    /// Kind 0 with 20, from `STARTUP`: sound 0. Sound is M8's.
    StartupSound,
    /// Kind 0 with 50 + the player, from answering a phone: his phone lock
    /// ends.
    PhoneLockOver,
    /// Kind 0 with 200 + a car, from `PARK`: the car parked in the garage
    /// is taken away, if it is still there.
    RemoveCar(u64),
}

/// A declaration as the interpreter keeps it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Decl {
    pub label: i32,
    /// `None` for a name the original does not know.
    pub kind: Option<DeclKind>,
    pub flag: u8,
    /// As written: blocks or the original's pixels (64 to a block).
    pub pos: [i32; 3],
    /// Converted from a pixel TARGET to a CAR. Its coordinates keep their units.
    /// Stored in the checkpoint's PXC1 tail.
    #[serde(skip)]
    pub(crate) pixel_car: bool,
    pub nums: Vec<i32>,
    pub source_line: usize,
    /// Record +4: a counter's value, a trigger's index, or -1.
    pub handle: i32,
    /// Record +8.
    pub second: i32,
}

impl Decl {
    fn is_gate(&self) -> bool {
        matches!(
            self.kind,
            Some(
                DeclKind::SpecificDoor
                    | DeclKind::Barrier
                    | DeclKind::BasicBarrier
                    | DeclKind::ModelBarrier
                    | DeclKind::SpecificBarr
            )
        )
    }

    fn door_radius(&self) -> i32 {
        match self.kind {
            Some(DeclKind::SpecificDoor) => 3,
            Some(DeclKind::Barrier | DeclKind::BasicBarrier | DeclKind::ModelBarrier) => 1,
            _ => DOOR_RADIUS,
        }
    }

    fn last_door_frame(&self) -> u8 {
        let index = match self.kind {
            Some(DeclKind::Barrier | DeclKind::BasicBarrier) => 1,
            Some(DeclKind::ModelBarrier | DeclKind::SpecificBarr) => 2,
            _ => return DOOR_FRAMES - 1,
        };
        (self.nums.get(index).copied().unwrap_or(0).clamp(1, 255) - 1) as u8
    }
}

/// A command. Its numbers can change as it runs: `SURVIVE` counts in its
/// `p3`, and `KICKSTART` writes its record into `p4` and its slot into `p5`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Cmd {
    pub label: i32,
    /// `None` for a name the original does not know.
    pub op: Option<Op>,
    pub name: String,
    pub p: [i32; 5],
    pub source_line: usize,
}

/// A process slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Proc {
    pub in_use: bool,
    /// The command it is on, by index.
    pub cmd: usize,
    /// 1 when it has just arrived at the command; commands count it up.
    pub state: u16,
    /// The trigger that started it, or -1.
    pub trigger: i32,
    /// The slot that started it, or -1: the root of the chain is paid.
    pub parent: i32,
    /// `RESET` spares 1 (`KEEP_THIS_PROC`) and 2.
    pub keep: i32,
    /// A second counter, which `ANSWER` counts its rings in. It
    /// is kept from command to command and from one process to the next in
    /// the slot; only ending another process clears it.
    #[serde(default)]
    pub x2: i16,
}

impl Proc {
    const FREE: Proc = Proc {
        in_use: false,
        cmd: 0,
        state: 0,
        trigger: -1,
        parent: -1,
        keep: 0,
        x2: 0,
    };
}

/// What the arrow follows (its target is re-read each frame). The
/// player target (4) is still unused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Follows {
    /// 1: a fixed point (`ARROW`).
    Point,
    /// 0: a car the script made, by its handle (`ARROWCAR`).
    Car(usize),
    /// 3: a slot in the pedestrian pool (`ARROWPED`).
    Ped(usize),
    /// A seated mission pedestrian, identified by the traffic car serial.
    Driver(u64),
}

/// The arrow `ARROW` and `ARROWCAR` put up (the first of the original's
/// arrows), in the original's pixels: 16.16, 64 to a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Arrow {
    pub follows: Follows,
    /// What it points at: x, y and z. A car's x and y are read
    /// again each frame; its height is not kept.
    pub target: [i32; 3],
    /// How far it has eased out towards a target in view, whole
    /// pixels. It can go below 0 close to the target.
    pub ease: i32,
    /// Where it stands now: x, y and its angle
    /// (1024 a turn, counter-clockwise from north, `ppc_fixed::dos_trig`).
    /// `None` until the frame's placement.
    pub at: Option<(i32, i32, i32)>,
    /// Where the player was when it was placed, 16.16: ours, so that it can
    /// be drawn with him between game frames.
    pub from: (i32, i32),
}

/// How far short of the target the arrow keeps, by the margin's kind
/// (32 pixels for kind 0, the only one `ARROW` sets; kind 1 is 38
/// and kind 2 is 32 + 6 × (n + 1), set by commands not yet specified).
const ARROW_MARGIN: i32 = 32;
/// Pixels a frame the arrow eases out or back.
const ARROW_EASE_STEP: i32 = 8;

/// A text a command shows, by its key in the text file (the key's decimal
/// digits name it). The world passes it on to the HUD.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Brief {
    /// The brief box at the bottom of the screen, with an icon.
    /// `BRIEF` shows the phone (kind 0),
    /// `SPEECH_BRIEF` the talk icon (kind 1), `MOBILE_BRIEF` the mobile
    /// (kind 2).
    Box { icon: BriefKind, key: i32 },
    /// The pager at the top left (`P_BRIEF`), and for `P_BRIEF_TIMED` the
    /// seconds counting down beside it, as AmiGTA1 shows it; the original's
    /// pager layout is not yet specified (pending a DOSBox-X probe).
    Pager { key: i32, secs: Option<i32> },
    /// `MESSAGE_BRIEF`'s big card in the middle of the screen, as AmiGTA1
    /// shows it.
    Big { key: i32 },
    /// `CANCEL_BRIEFING`: the pager is taken down, as AmiGTA1 does it.
    PagerOff,
    /// Clear active mission messages.
    Clear,
}

/// An object the script put down with `DROP_ON`: a `FUTURE`'s drop-off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DropOff {
    /// The `FUTURE` it stands for.
    pub label: i32,
    /// Where it stands, in the original's pixels: x, y and z.
    pub at: [i32; 3],
    /// Its object in the style's object list (the `FUTURE`'s first number).
    pub object: i32,
    /// Its turn, 1024 steps a turn: always 0. GTA8.EXE ignores the
    /// `FUTURE`'s second number (docs/M6B_PROBES.md, TELEPHONE turn).
    pub turn: i32,
    /// Taken away by `KILL_DROP` or `KILL_OBJ`. The record stays, so a
    /// later `KILL_DROP` still finds it and `DROP_ON` puts it back.
    pub gone: bool,
}

/// An `OBJECT` declaration placed when the section loads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MissionObject {
    /// The `OBJECT` declaration's label.
    pub label: i32,
    /// Where it stands, in the original's pixels: x, y and z.
    pub at: [i32; 3],
    /// Its object in the style's object list (the declaration's first number).
    pub object: i32,
    /// Its turn, 1024 steps a turn (the declaration's second number).
    pub turn: i32,
    /// Taken away by `KILL_OBJ` or `KILL_DROP`. The record stays so a later
    /// `KILL_DROP` still finds it and takes `p2`.
    pub gone: bool,
}

/// The lowest key a brief can have: below it the original stops (error -246).
const FIRST_BRIEF_KEY: i32 = 1000;

/// One section's script, running.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Vm {
    // Optional DBY1 checkpoint tail keeps existing VM records readable.
    #[serde(skip)]
    pub(crate) drive_by: bool,
    pub section: u32,
    pub decls: Vec<Decl>,
    decl_labels: BTreeMap<i32, usize>,
    pub cmds: Vec<Cmd>,
    cmd_labels: BTreeMap<i32, usize>,
    #[serde(with = "serde_big_array::BigArray")]
    pub procs: [Proc; SLOTS],
    pub triggers: Vec<Trigger>,
    /// Child slots, or -1 for an empty entry.
    kicks: Vec<[i32; KICK_SLOTS]>,
    /// `STARTUP` has run: it runs once a game.
    started: bool,
    /// The arrow, while it is up.
    pub arrow: Option<Arrow>,
    /// The second, red arrow (`RED_ARROW`), while it is up. It points at a
    /// fixed point.
    #[serde(skip)]
    pub red_arrow: Option<Arrow>,
    /// The objects `DROP_ON` put down, in the order it did.
    #[serde(skip)]
    pub drops: Vec<DropOff>,
    /// The `OBJECT` declarations placed at section load, in declaration order.
    #[serde(skip)]
    pub objects: Vec<MissionObject>,
    /// The door records, in load order.
    pub doors: Vec<Door>,
    #[serde(skip)]
    pub cranes: Vec<super::crane::Crane>,
    /// An `MPHONE` is ringing: one rings at a time.
    pub ringing: bool,
    /// He answered a phone in the last 250 frames: no `MPHONES`
    /// starts and no `MPHONE` rings or answers.
    pub phone_lock: bool,
    /// The phones made, in load order. A `TELEPHONE`'s handle is its index
    /// here (the original's is its object's), -1 when none was made or once it
    /// is answered; the phone itself stays.
    pub phones: Vec<Phone>,
    /// Cars the script has made or captured, in the order first bound:
    /// the world's handle for each. Such a declaration has become a `CAR`
    /// whose handle is its index here (the original's is the car's own index).
    pub cars: Vec<u64>,
    /// The PLAYER's starting car, then the most recent car occupied, even on foot.
    #[serde(skip)]
    pub(crate) last_player_car: Option<u64>,
    /// Declarations borrowing a car through GET_CAR_INFO. RESET drops the
    /// binding without unlocking or releasing the actual owner's vehicle.
    #[serde(skip)]
    pub(crate) car_aliases: BTreeSet<usize>,
    /// Serials of temporary people created since the last mission cleanup.
    // Stored after the v2 checkpoint fields so older VM records still decode.
    #[serde(skip)]
    pub(crate) temporary_peds: Vec<u64>,
    /// Latest PED_ON serial by declaration label, independent of pool slot reuse.
    #[serde(skip)]
    pub(crate) ped_serials: BTreeMap<i32, u64>,
    /// GET_DRIVER_INFO aliases an occupied vehicle without spawning a pedestrian.
    #[serde(skip)]
    pub(crate) seated_drivers: BTreeMap<i32, u64>,
    /// Cars whose seated driver has been dressed via `PED_POLICE` before
    /// `PED_OUT_OF_CAR` spawns his on-foot pedestrian.
    #[serde(skip)]
    pub(crate) seated_police: BTreeSet<u64>,
    /// Cars whose occupants were targeted by EXPL_PED. The original's
    /// car death checks succeed while the vehicle and driver remain active.
    #[serde(skip)]
    pub(crate) expl_ped_cars: BTreeSet<u64>,
    /// Cars whose driver boarded under a type-2 order. CAR_ON drivers do
    /// not satisfy DUMMY_DRIVE_ON, even when named by GET_DRIVER_INFO.
    #[serde(skip)]
    pub(crate) boarded_cars: BTreeSet<u64>,
    /// `PED_BACK`'s orders not carried out yet: a pedestrian's label, and
    /// the label and serial of the car he walks to.
    #[serde(skip)]
    pub(crate) boarding: BTreeMap<i32, (i32, u64)>,
    /// `PED_BACK`'s passengers by label, and the car each sits in. Like a
    /// seated driver, he has no slot in the pedestrian pool while in it.
    #[serde(skip)]
    pub(crate) passengers: BTreeMap<i32, u64>,
    /// Five positional sound sources in original game pixels, in allocation order.
    #[serde(skip)]
    pub bank_alarms: [Option<[i32; 3]>; 5],
    /// Signed player countdown written by FREEZE_TIMED, in DOS game frames.
    #[serde(skip)]
    pub(crate) freeze_timer: i32,
    /// The slots, by bit, whose process is a job: the line an answered
    /// phone took, and the children it kicked off. A kill frenzy's trigger
    /// does not start while one of them runs (the owner's ruling).
    #[serde(skip)]
    pub(crate) jobs: u32,
    /// The car each `DAMAGE_TRIG` (by trigger index) has latched on to:
    /// the one he drove into its square.
    #[serde(skip)]
    pub(crate) damage_latch: BTreeMap<usize, u64>,
    /// How many frames running each armed `CARWAIT_TRIG` or
    /// `CARSTUCK_TRIG` (by trigger index) has seen its car stand still on
    /// screen (off the road, for `CARSTUCK_TRIG`).
    #[serde(skip)]
    pub(crate) carwait_still: BTreeMap<usize, u32>,
    /// The car the player is parking (`PARK`), from the first
    /// frame he sits in one with the command running.
    park_car: Option<u64>,
    /// The event clock: one a game frame.
    clock: u32,
    /// Timed events, soonest first: (due, event).
    events: Vec<(u32, Event)>,
    /// Texts shown since the last [`Vm::drain_briefs`].
    briefs: Vec<Brief>,
    /// The running process's second counter while its command runs
    /// is read from its slot first and written back after, even
    /// into a slot the command has just freed.
    #[serde(skip)]
    cur_x2: i16,
    /// Commands already logged as waiting, by index, so each is logged once.
    waiting: BTreeSet<usize>,
    log: Vec<String>,
}

/// What one command did with its process.
enum Step {
    /// Stays on the command (counting, waiting, idling).
    Stay,
    /// Moved on (the case has set the command).
    Moved,
    /// Cannot be done here yet: logged once, and the process waits on it.
    Wait(&'static str),
}

impl Vm {
    /// The script of `section`, with its triggers made and armed.
    pub fn new(section: &Section) -> Vm {
        let mut vm = Vm {
            section: section.id,
            decls: Vec::with_capacity(section.decls.len()),
            decl_labels: BTreeMap::new(),
            cmds: Vec::with_capacity(section.cmds.len()),
            cmd_labels: BTreeMap::new(),
            procs: [Proc::FREE; SLOTS],
            triggers: Vec::new(),
            kicks: Vec::new(),
            started: false,
            arrow: None,
            red_arrow: None,
            drive_by: false,
            drops: Vec::new(),
            objects: Vec::new(),
            doors: Vec::new(),
            cranes: Vec::new(),
            ringing: false,
            phone_lock: false,
            phones: Vec::new(),
            cars: Vec::new(),
            last_player_car: None,
            car_aliases: BTreeSet::new(),
            bank_alarms: [None; 5],
            freeze_timer: 0,
            temporary_peds: Vec::new(),
            ped_serials: BTreeMap::new(),
            seated_drivers: BTreeMap::new(),
            seated_police: BTreeSet::new(),
            expl_ped_cars: BTreeSet::new(),
            boarded_cars: BTreeSet::new(),
            boarding: BTreeMap::new(),
            passengers: BTreeMap::new(),
            park_car: None,
            jobs: 0,
            damage_latch: BTreeMap::new(),
            carwait_still: BTreeMap::new(),
            clock: 0,
            events: Vec::new(),
            briefs: Vec::new(),
            cur_x2: 0,
            waiting: BTreeSet::new(),
            log: Vec::new(),
        };
        for (i, d) in section.decls.iter().enumerate() {
            vm.load_decl(i, d);
        }
        for (i, c) in section.cmds.iter().enumerate() {
            let mut p = [0; 5];
            for (k, v) in p.iter_mut().enumerate() {
                *v = c.p(k + 1);
            }
            // The original reads a label, a name and five numbers. A sixth
            // number (London 1961's `7260 MOBILE_BRIEF 0 -1 -1 0 0 1440`,
            // reached from `7211 CHECK_CAR`'s failure) is the next token for
            // its reader, which loses its place: running the line ended the
            // game in London 1969's executable (DOSBox-X, docs/M6B_PROBES.md,
            // MOBILE_BRIEF's sixth number), as an unknown command does. It
            // loads as one: the process waits there for good.
            let op = if c.nums.len() > 5 {
                None
            } else {
                Op::from_name(&c.name)
            };
            if op == Some(Op::Kickstart) {
                // Its input p4 is unused. Only a KICKSTART that has run owns a record.
                p[3] = -1;
            }
            // The loader writes each label's index; a later line with the same
            // label wins, as it does there.
            vm.cmd_labels.insert(c.id, i);
            vm.cmds.push(Cmd {
                label: c.id,
                op,
                name: c.name.clone(),
                p,
                source_line: c.source_line,
            });
        }
        // With the commands loaded, each player's slot starts at
        // command 0 (its trigger 0, its parent none), and slots 4 to 31 are
        // freed.
        vm.procs[PLAYER_SLOT as usize] = Proc {
            in_use: true,
            cmd: 0,
            state: 1,
            trigger: 0,
            parent: -1,
            keep: 0,
            x2: 0,
        };
        vm.restore_cranes();
        vm
    }

    pub(crate) fn restore_cranes(&mut self) {
        self.cranes.clear();
        for d in self
            .decls
            .iter_mut()
            .filter(|d| d.kind == Some(DeclKind::Crane))
            .take(4)
        {
            d.handle = self.cranes.len() as i32;
            self.cranes.push(super::crane::Crane::new(
                d.pos,
                d.nums.first().copied().unwrap_or(1),
                d.nums.get(1).copied().unwrap_or(0),
            ));
        }
    }

    /// The loader's handling of one declaration, by kind.
    fn load_decl(&mut self, index: usize, d: &ppc_formats::mission::Decl) {
        let kind = DeclKind::from_name(&d.kind);
        let a = d.nums.first().copied().unwrap_or(0);
        let b = d.nums.get(1).copied().unwrap_or(0);
        let flag = d.flag.and_then(|f| u8::try_from(f).ok()).unwrap_or(0);
        let mut decl = Decl {
            label: d.id,
            kind,
            flag,
            pos: d.pos,
            pixel_car: false,
            nums: d.nums.clone(),
            source_line: d.source_line,
            handle: -1,
            second: 0,
        };
        match kind {
            // Most kinds, and `POWERUP` and `FUTURECAR`: the first
            // two numbers into +4 and +8. A `POWERUP` is no more than that
            // until a `POWERUP_ON` makes its crate, and a `FUTURECAR` (its
            // model and turn) until a `PARKED_ON` makes its car.
            Some(
                DeclKind::Counter
                | DeclKind::Target
                | DeclKind::Future
                | DeclKind::Powerup
                | DeclKind::Futureped
                | DeclKind::Futurecar,
            ) => {
                decl.handle = a;
                decl.second = b;
            }
            // The counters: the first number, twice.
            Some(
                DeclKind::MissionCounter | DeclKind::SecretMissionCounter | DeclKind::MissionTotal,
            ) => {
                decl.handle = a;
                decl.second = a;
            }
            Some(DeclKind::Dummy) => decl.second = -1,
            Some(DeclKind::Object) => {
                decl.handle = self.make_object(&decl, a, b);
                decl.second = b;
            }
            // A door record, shut and off, its index in +4.
            Some(DeclKind::Door) => decl.handle = self.make_door(index, &decl),
            _ if decl.is_gate() => decl.handle = self.make_door(index, &decl),
            // A phone at the block's centre; +4 holds it,
            // +8 the first number when above 0 (otherwise -1).
            Some(DeclKind::Telephone) => {
                decl.handle = self.make_phone(&decl);
                decl.second = if a > 0 { a } else { -1 };
            }
            // The line it would start is the trigger of the
            // `MPHONES` its first number names; the radius is its second.
            Some(DeclKind::PhoneTogg) => {
                let phone = self.decls.get(self.decl_index(a)).map_or(-1, |m| m.handle);
                decl.handle = self.make_trigger(TYPE_PHONE_TOGG, index, &decl, phone, b);
            }
            // A `DUM_MISSION_TRIG` watches the car its third number names
            // (+0xc) and starts disarmed: DOSBox-X fired none until the
            // script `ENABLE`d them (docs/M6B_PROBES.md, SENDTO), as every
            // stock script does before it sends the car.
            // A `CORRECT_CAR_TRIG` keeps its car there too, and starts
            // disarmed as AmiGTA1 has it: all 55 stock ones are `ENABLE`d
            // before the job needs them (not measured).
            // So does a `CARDESTROY_TRIG`: AmiGTA1 arms none at load, and
            // every stock one is `ENABLE`d first (not measured).
            Some(
                k
                @ (DeclKind::DumMissionTrig | DeclKind::CorrectCarTrig | DeclKind::CardestroyTrig),
            ) => {
                let kind = trigger_type(k).unwrap_or(TYPE_DUM_MISSION_TRIG);
                decl.handle = self.make_trigger(kind, index, &decl, a, b);
                if let Some(t) = usize::try_from(decl.handle)
                    .ok()
                    .and_then(|h| self.triggers.get_mut(h))
                {
                    t.arg = d.nums.get(2).copied().unwrap_or(-1);
                    t.state = TriggerState::Disabled;
                }
            }
            // A `GUN_SCREEN_TRIG` keeps the man its second number names
            // (record +0xc), a `CARWAIT_TRIG` the car, and both start
            // disarmed: DOSBox-X fired neither until it was `ENABLE`d, though
            // its man was on screen as he shot, or its car stood there
            // (docs/M6B_PROBES.md, GUN_SCREEN_TRIG and CARWAIT_TRIG). Their
            // position is unused, and their radius holds that label. A
            // `CARSTUCK_TRIG` is read the same: the original's record starts
            // armed with no car and takes it at `ENABLE` (+0xc), which plays
            // as disarmed (DOSBox-X, docs/M6B_PROBES.md, CARSTUCK_TRIG).
            Some(
                k @ (DeclKind::GunScreenTrig | DeclKind::CarwaitTrig | DeclKind::CarstuckTrig),
            ) => {
                let kind = trigger_type(k).unwrap_or(TYPE_GUN_SCREEN_TRIG);
                decl.handle = self.make_trigger(kind, index, &decl, a, b);
                if let Some(t) = usize::try_from(decl.handle)
                    .ok()
                    .and_then(|h| self.triggers.get_mut(h))
                {
                    t.arg = b;
                    t.state = TriggerState::Disabled;
                }
            }
            // A `DAMAGE_TRIG` or `ALT_DAMAGE_TRIG` starts disarmed, as a
            // `DUM_MISSION_TRIG` does: each stock script `ENABLE`s its own
            // just before the job needs it (not measured; armed, a car
            // wrecked there before the job would start its line).
            Some(k @ (DeclKind::DamageTrig | DeclKind::AltDamageTrig)) => {
                let kind = trigger_type(k).unwrap_or(TYPE_DAMAGE_TRIG);
                decl.handle = self.make_trigger(kind, index, &decl, a, b);
                if let Some(t) = usize::try_from(decl.handle)
                    .ok()
                    .and_then(|h| self.triggers.get_mut(h))
                {
                    t.state = TriggerState::Disabled;
                }
            }
            // A `MOVING_TRIG_HIRED` is armed at load but has no car: its
            // record's +8 reads -1 until an `ENABLE` writes its car's handle
            // there, so one never `ENABLE`d never fires (DOSBox-X,
            // docs/M6B_PROBES.md, MOVING_TRIG_HIRED). ppc-sim keeps its
            // first number, the car's label, in `arg` for that `ENABLE`;
            // the original's +0xc reads -1.
            // A `MOVING_TRIG` loads the same way (DOSBox-X,
            // docs/M6B_PROBES.md, MOVING_TRIG). Its third number, the
            // original's +0xc, is not a line, and with 4, the only stock
            // value, it plays as a `MOVING_TRIG_HIRED`: ppc-sim drops it.
            Some(k @ (DeclKind::MovingTrigHired | DeclKind::MovingTrig)) => {
                let kind = trigger_type(k).unwrap_or(TYPE_MOVING_TRIG_HIRED);
                decl.handle = self.make_trigger(kind, index, &decl, -1, b);
                if let Some(t) = usize::try_from(decl.handle)
                    .ok()
                    .and_then(|h| self.triggers.get_mut(h))
                {
                    t.arg = a;
                }
            }
            // A `CARBOMB_TRIG` names its car first and its line second. It
            // has no radius, and its place is unused (AmiGTA1). It starts
            // disarmed, a guess: every stock one that can act is `ENABLE`d
            // just after he steals its car.
            Some(DeclKind::CarbombTrig) => {
                decl.handle = self.make_trigger(TYPE_CARBOMB_TRIG, index, &decl, b, 0);
                if let Some(t) = usize::try_from(decl.handle)
                    .ok()
                    .and_then(|h| self.triggers.get_mut(h))
                {
                    t.arg = a;
                    t.state = TriggerState::Disabled;
                }
            }
            // A `CORRECT_MOD_TRIG` keeps the model its third number names
            // at +0xc and starts armed: DOSBox-X's record read 1 at load,
            // and one never `ENABLE`d fired (docs/M6B_PROBES.md,
            // CORRECT_MOD_TRIG).
            Some(DeclKind::CorrectModTrig) => {
                decl.handle = self.make_trigger(TYPE_CORRECT_MOD_TRIG, index, &decl, a, b);
                if let Some(t) = usize::try_from(decl.handle)
                    .ok()
                    .and_then(|h| self.triggers.get_mut(h))
                {
                    t.arg = d.nums.get(2).copied().unwrap_or(-1);
                }
            }
            // A `DUM_PED_BLOCK_TRIG` keeps the man its third number names
            // (record +0xc) and starts armed: [103]'s bomb race needs its
            // never-`ENABLE`d 747 to fire.
            Some(DeclKind::DumPedBlockTrig) => {
                decl.handle = self.make_trigger(TYPE_DUM_PED_BLOCK_TRIG, index, &decl, a, b);
                if let Some(t) = usize::try_from(decl.handle)
                    .ok()
                    .and_then(|h| self.triggers.get_mut(h))
                {
                    t.arg = d.nums.get(2).copied().unwrap_or(-1);
                }
            }
            // A `PEDCAR_TRIG`, `L (0,0,0) PEDCAR_TRIG <line> <man> <car>`,
            // keeps its man at +0xc; its car is read from the declaration's
            // third number. It has no radius, and its place is unused
            // (AmiGTA1). It starts disarmed, as AmiGTA1 has it (not
            // measured): both stock ones are `ENABLE`d before
            // `CHANGE_PED_TYPE` sends their man to the car.
            Some(DeclKind::PedcarTrig) => {
                decl.handle = self.make_trigger(TYPE_PEDCAR_TRIG, index, &decl, a, 0);
                if let Some(t) = usize::try_from(decl.handle)
                    .ok()
                    .and_then(|h| self.triggers.get_mut(h))
                {
                    t.arg = b;
                    t.state = TriggerState::Disabled;
                }
            }
            Some(k) => {
                if let Some(t) = trigger_type(k) {
                    decl.handle = self.make_trigger(t, index, &decl, a, b);
                }
            }
            None => {}
        }
        self.decl_labels.insert(d.id, index);
        self.decls.push(decl);
    }

    /// The loader's `DOOR` case: a door
    /// record, shut and off, showing its first frame. Its numbers are its
    /// facing (0 to 3; 4 stops the original, any other is 0), its
    /// first frame and the floor tile under its row. Past the last record
    /// the original stops (error -1); ours: no record, logged.
    fn make_door(&mut self, decl: usize, d: &Decl) -> i32 {
        if self.doors.len() >= MAX_DOORS {
            self.log.push(format!(
                "mission: door {} has no record free: the original stops here",
                d.label
            ));
            return -1;
        }
        let num = |i: usize| d.nums.get(i).copied().unwrap_or(0);
        let facing = match num(0) {
            f @ 0..=3 => f as u8,
            4 => {
                self.log.push(format!(
                    "mission: door {} faces 4: the original stops here",
                    d.label
                ));
                0
            }
            _ => 0,
        };
        let [x, y, z] = d.pos;
        // AmiGTA1 doors_build: barriers carry an animation length in place
        // of the garage lid, and plain barriers put the length first.
        let (first, lid) = match d.kind {
            Some(DeclKind::Barrier | DeclKind::BasicBarrier) => (num(2), 0),
            Some(DeclKind::ModelBarrier | DeclKind::SpecificBarr) => (num(1), 0),
            _ => (num(1), num(2)),
        };
        self.doors.push(Door {
            state: DoorState::Shut,
            on: false,
            flag: d.flag,
            decl,
            place: DoorPlace {
                // The file counts its layers from the top (AmiGTA1).
                block: [x, y, crate::map::LAYERS - 1 - z],
                facing,
                lid: lid as u8,
            },
            first: first as u8,
            frame: 0,
            anim: None,
        });
        (self.doors.len() - 1) as i32
    }

    /// Make the doors in the map, as the section's loader does: the world
    /// was not there when the declarations were read.
    pub fn place_doors(&mut self, w: &mut dyn ScriptWorld) {
        for d in &self.doors {
            w.door_build(&d.place);
        }
    }

    /// Place section cars once. Restored declarations already converted to CAR
    /// keep their original fleet serial, even if the car has since been removed.
    pub(crate) fn place_parked(&mut self, w: &mut dyn ScriptWorld) {
        for d in &mut self.decls {
            // `PARKED_PIXELS` is a `PARKED` written in the original's
            // pixels, 64 to a block (MIAMI's tank, 3000). A `HELLS` is
            // a parked bike, written as a `PARKED` is: [2]'s `9330 STEAL
            // 273` has him take one, so it stands from the start (not
            // measured; AmiGTA1 makes none).
            let pixels = match d.kind {
                Some(DeclKind::Parked | DeclKind::Hells) => false,
                Some(DeclKind::ParkedPixels) => true,
                _ => continue,
            };
            let model = d.nums.first().copied().unwrap_or(0);
            let turn = d.nums.get(1).copied().unwrap_or(0);
            d.kind = Some(DeclKind::Car);
            d.handle = -1;
            let [bx, by, _] = if pixels { d.pos.map(|v| v >> 6) } else { d.pos };
            if (0..256).contains(&bx)
                && (0..256).contains(&by)
                && let Some(car) = if pixels {
                    w.car_on_pixels(model, d.pos, turn)
                } else {
                    w.car_on(model, d.pos, turn)
                }
            {
                d.handle = self.cars.len() as i32;
                self.cars.push(car);
            }
        }
        if self.last_player_car.is_none() {
            self.last_player_car = self
                .decls
                .iter()
                .find(|d| d.kind == Some(DeclKind::Player))
                .and_then(|d| d.nums.first())
                .and_then(|label| self.decl_labels.get(label))
                .and_then(|&index| self.bound_car(index))
                .map(|handle| self.cars[handle]);
        }
    }

    /// Make the section's `PED` declarations, as the original does when the
    /// level loads (`ped_decls.probe`, docs/M6B_PROBES.md): each stands
    /// where it is written, turned and dressed as it says, with or without
    /// the `1`, in the water or off the map. Then each takes its type, a
    /// follower (type 5) after the leader it names, as `CHANGE_PED_TYPE`
    /// would give it. Not on a checkpoint's restore: the pool and the
    /// serials it carries hold them.
    pub(crate) fn place_peds(&mut self, w: &mut dyn ScriptWorld) {
        let mut made = Vec::new();
        for (i, d) in self.decls.iter_mut().enumerate() {
            if d.kind != Some(DeclKind::Ped) || d.handle >= 0 {
                continue;
            }
            let turn = d.nums.get(1).copied().unwrap_or(0);
            let remap = d.nums.get(2).copied().unwrap_or(0);
            let Some((slot, serial)) = w.ped_on(d.pos, turn, remap) else {
                continue;
            };
            d.handle = slot as i32;
            self.ped_serials.insert(d.label, serial);
            if d.flag == 0 {
                self.temporary_peds.push(serial);
            }
            made.push(i);
        }
        for i in made {
            let d = &self.decls[i];
            let ty = d.nums.first().copied().unwrap_or(0);
            let leader = d.nums.get(3).copied().unwrap_or(0);
            let serial = self.ped_serials[&d.label];
            let goal = self.ped_goal(ty, leader, w);
            w.ped_type(serial, ty, goal);
        }
    }

    /// What a ped of the script's type `ty` goes after: the declaration
    /// `label` names, read live, as AmiGTA1 does only for a label above 0.
    /// A car not made (or gone) gives a type 2 nothing to board.
    fn ped_goal(&self, ty: i32, label: i32, w: &dyn ScriptWorld) -> PedGoal {
        if label <= 0 {
            return PedGoal::None;
        }
        let index = self.decl_index(label);
        let Some(d) = self.decls.get(index) else {
            return PedGoal::None;
        };
        match d.kind {
            Some(DeclKind::Player) => return PedGoal::Player,
            Some(DeclKind::Car) if ty == 2 && self.bound_car(index).is_none() => {
                return PedGoal::None;
            }
            _ => {}
        }
        let Some(at) = self.target_pixels(label, w) else {
            return PedGoal::None;
        };
        match usize::try_from(d.handle) {
            Ok(slot) if d.kind == Some(DeclKind::Ped) && w.ped_pos(slot).is_some() => {
                PedGoal::Ped { slot, at }
            }
            _ => match self.bound_car(index) {
                Some(car) => PedGoal::Car {
                    car: self.cars[car],
                    at,
                },
                None => PedGoal::Point(at),
            },
        }
    }

    /// Older checkpoints contain the gate declarations but no door records
    /// for them. Append the records to preserve existing door handles.
    pub(crate) fn restore_gate_records(&mut self, w: &mut dyn ScriptWorld) {
        for i in 0..self.decls.len() {
            if self.doors.len() >= MAX_DOORS {
                break;
            }
            let decl = &self.decls[i];
            if decl.is_gate() && decl.handle == -1 {
                let k = self.make_door(i, &decl.clone());
                self.decls[i].handle = k;
                w.door_build(&self.doors[k as usize].place);
            }
        }
    }

    /// Whether the mission's arrow points at `block` (its target is in the
    /// original's pixels, 16.16, 64 to a block).
    fn arrow_at(&self, block: [i32; 3]) -> bool {
        self.arrow
            .is_some_and(|a| a.target[0] >> 22 == block[0] && a.target[1] >> 22 == block[1])
    }

    /// The nearest active garage entrance (on, or pointed at by the arrow) within `extra` blocks past its
    /// car-opening radius: the point just outside the door (simulation
    /// pixels, 16.16), the way outward from the door as a block step, and
    /// whether he is inside the radius itself.
    fn garage_near(&self, x: i64, y: i64, layer: i32, extra: i32) -> Option<(GarageGuide, bool)> {
        let (bx, by) = ((x >> 21) as i32, (y >> 21) as i32);
        self.doors
            .iter()
            .filter(|d| {
                let r = self.decls[d.decl].door_radius();
                (d.on || self.arrow_at(d.place.block))
                    && d.place.block[2] == layer
                    && near(d.place.block, r + extra, bx, by)
            })
            .map(|d| {
                let [x, y, _] = d.place.block;
                let (x, y) = (i64::from(x) * 32, i64::from(y) * 32);
                // The mouth, the way out of it, and the turn that points back.
                let ((x, y), out, turn) = match d.place.facing {
                    0 => ((x - 5, y + 16), (-1, 0), 768),
                    1 => ((x + 37, y + 16), (1, 0), 256),
                    2 => ((x + 16, y - 5), (0, -1), 512),
                    _ => ((x + 16, y + 37), (0, 1), 0),
                };
                let inside = near(d.place.block, self.decls[d.decl].door_radius(), bx, by);
                let at = (x << 16, y << 16);
                (GarageGuide { at, out, turn }, inside)
            })
            .min_by_key(|&(GarageGuide { at: (tx, ty), .. }, _)| {
                let (dx, dy) = ((tx - x) >> 16, (ty - y) >> 16);
                dx * dx + dy * dy
            })
    }

    /// Where the view should sit while he drives up to an active garage, in
    /// simulation pixels (16.16). Within the door's radius it is the point
    /// just outside the door, where `PARK` leaves him. For
    /// [`GARAGE_CAMERA_REACH`] blocks before that it is halfway between the
    /// car and that point, so the view eases in and still holds the car.
    pub fn garage_camera_target(&self, x: i64, y: i64, layer: i32) -> Option<(i64, i64)> {
        let (GarageGuide { at: (tx, ty), .. }, inside) =
            self.garage_near(x, y, layer, GARAGE_CAMERA_REACH)?;
        Some(if inside {
            (tx, ty)
        } else {
            ((x + tx) / 2, (y + ty) / 2)
        })
    }

    /// The guide painted on the road up to an active garage, for the
    /// renderer: the point just outside the door (simulation pixels, 16.16),
    /// the step outward from the door in blocks, and the sprite turn that
    /// points back at it (the original's: counter-clockwise from north).
    /// Shown while he is within [`GARAGE_GUIDE_REACH`] blocks past the
    /// door's radius.
    pub fn garage_guide(&self, x: i64, y: i64, layer: i32) -> Option<GarageGuide> {
        Some(self.garage_near(x, y, layer, GARAGE_GUIDE_REACH)?.0)
    }

    /// Door `k` opens. Its block becomes field for good (block type
    /// 0x40), and its animation runs forwards from the first frame.
    /// ppc-sim takes its wall away now, as AmiGTA1 does.
    fn door_open(&mut self, k: usize, w: &mut dyn ScriptWorld) {
        let d = &mut self.doors[k];
        d.state = DoorState::Opening;
        d.frame = 0;
        d.anim = Some(DoorAnim {
            opening: true,
            step: 0,
            count: 0,
        });
        w.door_field(&d.place);
        w.door_wall(&d.place, false);
        self.log
            .push(format!("mission: door {} opens", self.decls[d.decl].label));
    }

    /// Door `k` starts to shut (as does the scan's close), whatever it
    /// was doing. Its animation runs backwards from the last frame, and
    /// ppc-sim puts its wall back now, as AmiGTA1 does.
    fn door_close(&mut self, k: usize, w: &mut dyn ScriptWorld) {
        let d = &mut self.doors[k];
        d.state = DoorState::Closing;
        d.frame = self.decls[d.decl].last_door_frame();
        d.anim = Some(DoorAnim {
            opening: false,
            step: 0,
            count: 0,
        });
        w.door_wall(&d.place, true);
        self.log
            .push(format!("mission: door {} closes", self.decls[d.decl].label));
    }

    /// Seat arriving type-2 drivers and transfer their script bindings.
    /// `PED_BACK`'s walkers, each frame: one whose car has gone or been
    /// written off stops where he is; one within [`BOARD_REACH`] of his car
    /// gets in and leaves the pool, as a seated driver has; the rest go on
    /// towards where it is now.
    fn step_boarding(&mut self, w: &mut dyn ScriptWorld) {
        self.boarded_cars
            .retain(|&car| w.driver_model(car).is_some() && w.car_health(car) > 0);
        for (slot, ped, car) in w.board_mission_drivers() {
            self.boarded_cars.insert(car);
            self.temporary_peds.retain(|&s| s != ped);
            self.ped_serials.retain(|label, serial| {
                if *serial != ped {
                    return true;
                }
                self.decls[self.decl_labels[label]].handle = -1;
                self.boarding.remove(label);
                self.seated_drivers.insert(*label, car);
                false
            });
            if let Some(arrow) = &mut self.arrow
                && arrow.follows == Follows::Ped(slot)
            {
                arrow.follows = Follows::Driver(car);
            }
        }
        let orders: Vec<_> = self.boarding.iter().map(|(&l, &o)| (l, o)).collect();
        for (label, (car_label, car)) in orders {
            let index = self.decl_index(label);
            let slot = self
                .decls
                .get(index)
                .and_then(|d| usize::try_from(d.handle).ok());
            let serial = self.ped_serials.get(&label).copied();
            let (Some(serial), Some([x, y, z])) = (serial, slot.and_then(|s| w.ped_pos(s))) else {
                self.boarding.remove(&label);
                continue;
            };
            if w.ped_dead(serial) {
                self.boarding.remove(&label);
                continue;
            }
            let Some((cx, cy)) = w.car_pos(car).filter(|_| w.car_health(car) > 0) else {
                self.boarding.remove(&label);
                w.ped_sendto(serial, [x >> 16, y >> 16, z >> 16], 0);
                continue;
            };
            let reach = ((x - cx) >> 16).abs().max(((y - cy) >> 16).abs());
            if reach > BOARD_REACH {
                w.ped_sendto(serial, [cx >> 16, cy >> 16, z >> 16], BOARD_PACE);
                continue;
            }
            w.ped_remove(serial);
            self.boarding.remove(&label);
            self.ped_serials.remove(&label);
            self.decls[index].handle = -1;
            self.passengers.insert(label, car);
            if let Some(arrow) = &mut self.arrow
                && slot.is_some_and(|s| arrow.follows == Follows::Ped(s))
            {
                arrow.follows = Follows::Driver(car);
            }
            self.log.push(format!(
                "mission: pedestrian {label} gets into car {car_label}"
            ));
        }
    }

    /// The car a seated driver or a passenger sits in.
    fn seat_of(&self, label: i32) -> Option<u64> {
        self.seated_drivers
            .get(&label)
            .or_else(|| self.passengers.get(&label))
            .copied()
    }

    /// A seated pedestrian's vehicle, while a named driver is still at the wheel.
    fn occupied_seat(&self, label: i32, w: &dyn ScriptWorld) -> Option<u64> {
        self.passengers.get(&label).copied().or_else(|| {
            let car = *self.seated_drivers.get(&label)?;
            w.driver_model(car).map(|_| car)
        })
    }

    /// Once a game frame before the script: each running door
    /// animation counts its frame; every [`DOOR_FRAME_DELAY`] it steps, and
    /// on its last frame the door is open or shut, with
    /// the garage door's sound (sample 0x26).
    fn step_doors(&mut self, w: &mut dyn ScriptWorld) {
        for k in 0..self.doors.len() {
            let d = &mut self.doors[k];
            let Some(a) = &mut d.anim else {
                continue;
            };
            a.count += 1;
            if a.count < DOOR_FRAME_DELAY {
                continue;
            }
            a.count = 0;
            let last_frame = self.decls[d.decl].last_door_frame();
            a.step = a.step.saturating_add(1).min(last_frame);
            let (opening, step) = (a.opening, a.step);
            d.frame = if opening { step } else { last_frame - step };
            if step == last_frame {
                d.anim = None;
                d.state = if opening {
                    DoorState::Open
                } else {
                    DoorState::Shut
                };
                w.door_sound(&d.place);
                let what = if opening { "open" } else { "shut" };
                self.log.push(format!(
                    "mission: door {} is {what}",
                    self.decls[d.decl].label
                ));
            }
        }
    }

    /// The scan's door pass, before the triggers:
    /// each door that is on, open or shut, against the player. In range and
    /// shut, it opens if he passes its check: a `DOOR`'s (type 0) is that
    /// he is in a car (his state 0). Out of range and open, it shuts unless
    /// he is in its doorway.
    fn door_pass(&mut self, w: &mut dyn ScriptWorld, (bx, by): (i32, i32)) {
        let model = w.trigger_car_model();
        for k in 0..self.doors.len() {
            let d = &self.doors[k];
            if !d.on || !matches!(d.state, DoorState::Open | DoorState::Shut) {
                continue;
            }
            let decl = &self.decls[d.decl];
            if near(d.place.block, decl.door_radius(), bx, by) {
                if d.state == DoorState::Shut
                    && model.is_some_and(|model| self.door_admits(decl, model, w))
                {
                    self.door_open(k, w);
                }
            } else if d.state == DoorState::Open && !d.place.inside(bx, by) {
                self.door_close(k, w);
            }
        }
    }

    /// Vehicle conditions from AmiGTA1's doors_build and door_cond.
    fn door_admits(&self, decl: &Decl, model: u8, w: &dyn ScriptWorld) -> bool {
        match decl.kind {
            Some(DeclKind::Barrier) => matches!(model, 4 | 5 | 15 | 16 | 32 | 44),
            Some(DeclKind::ModelBarrier) => decl.nums.get(3) == Some(&i32::from(model)),
            Some(DeclKind::SpecificDoor | DeclKind::SpecificBarr) => {
                let car = decl
                    .nums
                    .get(3)
                    .and_then(|label| self.decl_labels.get(label))
                    .and_then(|&d| self.bound_car(d));
                // AmiGTA1 applies the identity check once the named car exists.
                car.is_none_or(|i| w.player_car() == Some(self.cars[i]))
                    && decl
                        .nums
                        .get(4)
                        .is_none_or(|&colour| colour < 0 || w.player_car_colour() == Some(colour))
            }
            _ => true,
        }
    }

    /// A phone (object 0x28) at the block's centre, turned by the
    /// second number. The object routine makes nothing off the map's blocks
    /// or heights, as for a crate.
    fn make_phone(&mut self, d: &Decl) -> i32 {
        let [x, y, z] = d.pos;
        if !(1..=255).contains(&x) || !(1..=255).contains(&y) || !(1..=5).contains(&z) {
            return -1;
        }
        self.phones.push(Phone {
            block: d.pos,
            turn: d.nums.get(1).copied().unwrap_or(0),
            frame: 0,
        });
        (self.phones.len() - 1) as i32
    }

    /// Place an `OBJECT` declaration at its exact original-pixel coordinates
    /// (`z` counting down from the top of the 6-layer map). Returns its index in
    /// [`Vm::objects`], or `-1` when out of bounds or invalid.
    fn make_object(&mut self, d: &Decl, object: i32, turn: i32) -> i32 {
        if !object_fits(d.pos, object) {
            return -1;
        }
        self.objects.push(MissionObject {
            label: d.label,
            at: d.pos,
            object,
            turn,
            gone: false,
        });
        (self.objects.len() - 1) as i32
    }

    /// Older checkpoints contain `OBJECT` declarations without an `OBJ1` tail.
    pub(crate) fn restore_objects(&mut self) {
        if !self.objects.is_empty() {
            return;
        }
        for i in 0..self.decls.len() {
            if self.decls[i].kind != Some(DeclKind::Object) {
                continue;
            }
            let decl = self.decls[i].clone();
            let a = decl.nums.first().copied().unwrap_or(0);
            let b = decl.nums.get(1).copied().unwrap_or(0);
            self.decls[i].handle = self.make_object(&decl, a, b);
            self.decls[i].second = b;
        }
    }

    /// The phone a `TELEPHONE`'s handle names, while it has one.
    fn phone_mut(&mut self, d: usize) -> Option<&mut Phone> {
        let h = usize::try_from(self.decls[d].handle).ok()?;
        self.phones.get_mut(h)
    }

    /// Set the frame of each of these phones that still has its handle.
    fn phones_frame(&mut self, phones: &[usize], frame: u8) {
        for &d in phones {
            if let Some(p) = self.phone_mut(d) {
                p.frame = frame;
            }
        }
    }

    /// A trigger record, armed. `TRIGGER`, `MPHONES`, `CARTRIGGER` and
    /// `DUM_MISSION_TRIG` give it the line to start (their first number)
    /// and the radius (their second: `CARTRIGGER`'s car); `PHONE_TOGG`
    /// gives the trigger it re-arms in place of the line. Every kind that
    /// makes a trigger gets its record here, in the original's order, so
    /// the numbering matches; the loader sets the watch triggers' extra
    /// number and starting state, and the kinds the scan does not check
    /// never fire.
    fn make_trigger(&mut self, kind: u8, decl: usize, d: &Decl, a: i32, b: i32) -> i32 {
        if self.triggers.len() >= MAX_TRIGGERS {
            return -1;
        }
        let index = self.triggers.len() as i32;
        self.triggers.push(Trigger {
            state: TriggerState::Armed,
            kind,
            line: a,
            arg: -1,
            block: d.pos,
            radius: b,
            delay: 0,
            kill: -1,
            flag: d.flag,
            decl,
        });
        index
    }

    /// The declaration a label names. The original's label table is never
    /// cleared, so a label the section lacks reads record 0.
    fn decl_index(&self, label: i32) -> usize {
        self.decl_labels.get(&label).copied().unwrap_or(0)
    }

    /// Resolve the target each time it is read, as in AmiGTA1's live_pos.
    /// An unbound target keeps its declaration coordinates.
    fn target_pixels(&self, label: i32, w: &dyn ScriptWorld) -> Option<[i32; 3]> {
        let index = self.decl_index(label);
        let d = self.decls.get(index)?;
        if d.kind == Some(DeclKind::Ped)
            && let Ok(slot) = usize::try_from(d.handle)
            && let Some(pos) = w.ped_pos(slot)
        {
            return Some(pos.map(|px| px >> 16));
        }
        let [x, y, z] = original_pixels(d);
        let live = match d.kind {
            Some(DeclKind::Player) => Some(w.player_view().at),
            Some(DeclKind::Ped) => self
                .occupied_seat(d.label, w)
                .and_then(|car| w.car_pos(car)),
            Some(DeclKind::Car) => self.bound_car(index).and_then(|i| w.car_pos(self.cars[i])),
            _ => None,
        };
        Some(live.map_or([x, y, z], |(cx, cy)| [cx >> 16, cy >> 16, z]))
    }

    /// Where `ARROW` points and `PED_SENDTO` walks: `label`'s place as
    /// [`Self::target_pixels`] reads it, a block corner nudged to the
    /// block's centre (the original's rule, AmiGTA1's
    /// `gta_script_decl_pos`), so a block declaration names its middle.
    fn walk_point(&self, label: i32, w: &dyn ScriptWorld) -> Option<[i32; 3]> {
        let [mut x, mut y, z] = self.target_pixels(label, w)?;
        if x % 64 == 0 && y % 64 == 0 {
            x += 32;
            y += 32;
        }
        Some([x, y, z])
    }

    /// The made pedestrian on foot that `label` names, by serial: not
    /// unmade, not seated in a car, not dead or gone.
    fn ped_on_foot(&self, label: i32, w: &dyn ScriptWorld) -> Option<u64> {
        let d = self.decls.get(self.decl_index(label))?;
        if self.seat_of(d.label).is_some() {
            return None;
        }
        let serial = *self.ped_serials.get(&d.label)?;
        (!w.ped_dead(serial)).then_some(serial)
    }

    /// Older checkpoints saved alarm positions but did not store the slot on
    /// the declaration. Before OFF was implemented, allocation was sequential.
    pub(crate) fn restore_legacy_alarm_slots(&mut self) {
        for d in &mut self.decls {
            if d.kind == Some(DeclKind::Dummy) {
                d.second = -1;
            }
        }
        if self.bank_alarms.iter().all(Option::is_none) {
            return;
        }
        for cmd in &self.cmds {
            if cmd.op == Some(Op::BankAlarmOn) {
                let index = self.decl_index(cmd.p[3]);
                if let Some(d) = self.decls.get_mut(index) {
                    let [x, y, z] = original_pixels(d);
                    if let Some(i) = self
                        .bank_alarms
                        .iter()
                        .rposition(|s| *s == Some([x + 32, y + 32, z]))
                    {
                        d.second = i as i32;
                    }
                }
            }
        }
    }

    /// The crate declaration used by POWERUP_OFF and IS_POWERUP_DONE.
    fn powerup(&self, label: i32) -> Option<usize> {
        let d = self.decl_index(label);
        (self.decls.get(d)?.kind == Some(DeclKind::Powerup)).then_some(d)
    }

    /// The command a label names; a missing label lands on command 0.
    fn cmd_index(&self, label: i32) -> usize {
        self.cmd_labels.get(&label).copied().unwrap_or(0)
    }

    /// The texts shown since the last call, oldest first.
    pub fn drain_briefs(&mut self) -> Vec<Brief> {
        std::mem::take(&mut self.briefs)
    }

    /// The log lines since the last call.
    pub fn drain_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }

    /// The running processes: slot, the label of the command each is on,
    /// and its name.
    pub fn running(&self) -> Vec<(usize, i32, &str)> {
        self.procs
            .iter()
            .enumerate()
            .filter(|(_, p)| p.in_use)
            .map(|(s, p)| match self.cmds.get(p.cmd) {
                Some(c) => (s, c.label, c.name.as_str()),
                None => (s, -1, "past the end"),
            })
            .collect()
    }

    /// Enabled `MPHONES` payphone banks that still have unanswered phones.
    pub fn available_phone_banks(&self) -> Vec<PhoneBank> {
        self.triggers
            .iter()
            .filter(|trig| trig.kind == TYPE_MPHONES && trig.state != TriggerState::Disabled)
            .filter_map(|trig| {
                let &ci = self.cmd_labels.get(&trig.line)?;
                let cmd = self.cmds.get(ci)?;
                if cmd.op != Some(Op::Mphone) {
                    return None;
                }
                let first = cmd.p[0];
                let count = cmd.p[2];
                if count <= 0 {
                    return None;
                }
                let last = first.saturating_add(count.saturating_sub(1));
                let remaining = self
                    .decl_labels
                    .range(first..=last.max(first))
                    .filter(|&(_, &d)| {
                        self.decls[d].kind == Some(DeclKind::Telephone) && self.decls[d].handle >= 0
                    })
                    .count();
                (remaining > 0).then_some(PhoneBank {
                    block: [trig.block[0], trig.block[1]],
                    remaining,
                })
            })
            .collect()
    }

    /// One simulation tick: a game frame of the script when `dos_frame` is true.
    pub fn tick(&mut self, w: &mut dyn ScriptWorld, dos_frame: bool) {
        if dos_frame {
            self.run_frame(w);
        }
    }

    /// One game frame: the events due, the trigger scan, then every process
    /// once.
    pub fn run_frame(&mut self, w: &mut dyn ScriptWorld) {
        if let Some(car) = w.occupied_car() {
            self.last_player_car = Some(car);
        }
        self.expl_ped_cars.retain(|&car| w.car_pos(car).is_some());
        self.run_events(w);
        self.step_doors(w);
        self.step_boarding(w);
        for (index, crane) in self.cranes.iter_mut().enumerate() {
            crane.tick(index, w);
        }
        self.scan_triggers(w);
        for slot in 0..SLOTS {
            if !self.procs[slot].in_use {
                continue;
            }
            self.step(slot, w);
            // After every command: the network game's points target met
            // ends every process (the slots freed, nothing re-armed). Never
            // in a single-player game (DOSBox-X): there a level ends by its
            // own `SCORE_CHECK`.
            if w.target_reached() {
                for p in &mut self.procs {
                    p.in_use = false;
                }
                self.log
                    .push("mission: the points target is met; every process ends".into());
            }
        }
        if self.freeze_timer > 0 {
            self.freeze_timer -= 1;
        }
        self.place_arrow(w);
    }

    /// The arrows' frame: each is placed by [`ease_arrow`], the red one
    /// at its fixed point and the first at its target read again.
    ///
    /// A car's position is read again first; if it is gone from
    /// the world, the arrow keeps pointing where it last was.
    ///
    /// The original leaves the arrow out while its target is exactly where
    /// the player is, z included. That is so while he drives the car it
    /// follows (in a car his position is the car's), and ppc-sim tests that
    /// case. A player standing on the ground is 2 pixels above a
    /// declaration's z, so a fixed point never passes the test.
    fn place_arrow(&mut self, w: &dyn ScriptWorld) {
        // The red arrow points at a fixed point, placed as the first is.
        if let Some(red) = &mut self.red_arrow {
            if let Follows::Car(i) = red.follows {
                let car = self.cars[i];
                if w.player_car() == Some(car) {
                    red.at = None;
                } else {
                    if let Some((x, y)) = w.car_pos(car) {
                        red.target[0] = x;
                        red.target[1] = y;
                    }
                    ease_arrow(red, w);
                }
            } else {
                ease_arrow(red, w);
            }
        }
        // A passenger's car needs no driver to be followed.
        let carries = |car: u64| self.passengers.values().any(|&c| c == car);
        let held = match self.arrow {
            Some(Arrow {
                follows: Follows::Driver(car),
                ..
            }) => carries(car),
            _ => false,
        };
        let Some(arrow) = &mut self.arrow else {
            return;
        };
        if let Follows::Car(i) = arrow.follows {
            let car = self.cars[i];
            if w.player_car() == Some(car) {
                arrow.at = None;
                return;
            }
            if let Some((x, y)) = w.car_pos(car) {
                arrow.target[0] = x;
                arrow.target[1] = y;
            }
        }
        if let Follows::Driver(car) = arrow.follows {
            let seated = held || w.driver_model(car).is_some();
            let Some((x, y)) = w.car_pos(car).filter(|_| seated) else {
                arrow.at = None;
                return;
            };
            arrow.target[0] = x;
            arrow.target[1] = y;
        }
        if let Follows::Ped(slot) = arrow.follows {
            arrow.target = w.ped_pos(slot).unwrap_or([0; 3]);
        }
        ease_arrow(arrow, w);
    }

    /// Queue an event `frames` from now. It goes before the
    /// first one due at the same time or later.
    fn schedule(&mut self, frames: u32, e: Event) {
        let due = self.clock.wrapping_add(frames);
        let at = self.events.partition_point(|&(d, _)| d < due);
        self.events.insert(at, (due, e));
    }
    /// The events due now, then the clock moves on.
    fn run_events(&mut self, w: &mut dyn ScriptWorld) {
        while self.events.first().is_some_and(|&(d, _)| d == self.clock) {
            let (_, e) = self.events.remove(0);
            match e {
                Event::StartupSound => {
                    self.log.push("mission: STARTUP's sound 0 is due".into());
                    w.say_voice(crate::audio::voice::STARTUP);
                }
                Event::PhoneLockOver => {
                    self.phone_lock = false;
                    self.log.push("mission: the phones can ring again".into());
                }
                Event::RemoveCar(car) => w.car_remove(car),
            }
        }
        self.clock = self.clock.wrapping_add(1);
    }

    /// The script triggers of the original's scan, in record order,
    /// for the one player. Types 4 (`TRIGGER`), 12 (`MPHONES`) and 13
    /// (`PHONE_TOGG`) are ported; the others' records stay as they are.
    fn scan_triggers(&mut self, w: &mut dyn ScriptWorld) {
        // A player getting in or out of a car (his state 1) is skipped for
        // every trigger.
        let Some((bx, by)) = w.trigger_block() else {
            return;
        };
        self.door_pass(w, (bx, by));
        let car = w.trigger_car_model();
        let fired = w.player_fired();
        for t in 0..self.triggers.len() {
            let (state, kind) = (self.triggers[t].state, self.triggers[t].kind);
            if state == TriggerState::Disabled
                || !matches!(
                    kind,
                    TYPE_TRIGGER
                        | TYPE_MPHONES
                        | TYPE_PHONE_TOGG
                        | TYPE_CARTRIGGER
                        | TYPE_DUM_MISSION_TRIG
                        | TYPE_CORRECT_MOD_TRIG
                        | TYPE_CORRECT_CAR_TRIG
                        | TYPE_CARDESTROY_TRIG
                        | TYPE_DAMAGE_TRIG
                        | TYPE_ALT_DAMAGE_TRIG
                        | TYPE_GUN_TRIG
                        | TYPE_GUN_SCREEN_TRIG
                        | TYPE_CARWAIT_TRIG
                        | TYPE_CARSTUCK_TRIG
                        | TYPE_MOVING_TRIG_HIRED
                        | TYPE_MOVING_TRIG
                        | TYPE_CARBOMB_TRIG
                        | TYPE_DUM_PED_BLOCK_TRIG
                        | TYPE_PEDCAR_TRIG
                )
            {
                continue;
            }
            // `GUN_TRIG`'s own check: he fired a gun this frame, on his own
            // block in its square. Standing there, punching, or shooting
            // into it from outside does nothing (DOSBox-X,
            // docs/M6B_PROBES.md, GUN_TRIG).
            if kind == TYPE_GUN_TRIG && !fired {
                continue;
            }
            // `DAMAGE_TRIG`'s own check: the car it has latched on to,
            // wrecked inside its square.
            if matches!(kind, TYPE_DAMAGE_TRIG | TYPE_ALT_DAMAGE_TRIG) {
                if state == TriggerState::Armed && self.damage_check(t, w, (bx, by)) {
                    self.triggers[t].state = TriggerState::Firing;
                    self.fire(t, bx, by);
                    // Only `DAMAGE_TRIG` ends a `SET_KILLTRIG` process
                    // (AmiGTA1's `kill_on_fire`).
                    let kill = self.triggers[t].kill;
                    if kind == TYPE_DAMAGE_TRIG && kill > -1 {
                        self.kill(kill as usize);
                    }
                }
                continue;
            }
            // `CARDESTROY_TRIG`'s own check: the car its third number names
            // is a wreck inside its square while he is not at its wheel
            // (AmiGTA1's `watch_tick`). His own block plays no part.
            if kind == TYPE_CARDESTROY_TRIG {
                if state == TriggerState::Armed && self.watched_car_wrecked_in_square(t, w) {
                    self.triggers[t].state = TriggerState::Firing;
                    self.fire(t, bx, by);
                    let kill = self.triggers[t].kill;
                    if kill > -1 {
                        self.kill(kill as usize);
                    }
                }
                continue;
            }
            // `CARBOMB_TRIG`'s own check: he is at the wheel of the car its
            // first number names, and it has a bomb in it (AmiGTA1's
            // `watch_tick`). The job moves on as the bomb shop fits it,
            // while he still sits in the car (the owner, 2026-12-11). His
            // block and its place play no part.
            if kind == TYPE_CARBOMB_TRIG {
                let car = self.triggers[t].arg;
                if state == TriggerState::Armed
                    && self.drives_car(car, w)
                    && self.car_bombed(car, w)
                {
                    self.triggers[t].state = TriggerState::Firing;
                    self.fire(t, bx, by);
                    let kill = self.triggers[t].kill;
                    if kill > -1 {
                        self.kill(kill as usize);
                    }
                }
                continue;
            }
            // `DUM_PED_BLOCK_TRIG`'s own check: the man its third number
            // names is within its radius of its block, z not looked at
            // (AmiGTA1's `watch_tick`). Not made, dead or gone, it waits.
            // His own block plays no part.
            if kind == TYPE_DUM_PED_BLOCK_TRIG {
                let trig = &self.triggers[t];
                if state == TriggerState::Armed
                    && self
                        .watched_ped_block(t, w)
                        .is_some_and(|(px, py)| near(trig.block, trig.radius, px, py))
                {
                    self.triggers[t].state = TriggerState::Firing;
                    self.fire(t, bx, by);
                    let kill = self.triggers[t].kill;
                    if kill > -1 {
                        self.kill(kill as usize);
                    }
                }
                continue;
            }
            // `PEDCAR_TRIG`'s own check: the man it names sits in the car
            // its declaration's third number names (AmiGTA1's
            // `watch_tick`). `step_boarding` has seated this frame's
            // arrivals already. Before either is made, or once the car is
            // gone, it waits. His block and its place play no part.
            if kind == TYPE_PEDCAR_TRIG {
                if state == TriggerState::Armed && self.pedcar_seated(t, w) {
                    self.triggers[t].state = TriggerState::Firing;
                    self.fire(t, bx, by);
                    let kill = self.triggers[t].kill;
                    if kill > -1 {
                        self.kill(kill as usize);
                    }
                }
                continue;
            }
            // `GUN_SCREEN_TRIG`'s own check: he fired a gun on foot this frame
            // while the man its second number names was on screen
            // (DOSBox-X, docs/M6B_PROBES.md, GUN_SCREEN_TRIG). Its place
            // plays no part.
            if kind == TYPE_GUN_SCREEN_TRIG {
                if state == TriggerState::Armed
                    && fired
                    && w.player_on_foot()
                    && self.watched_ped_on_screen(t, w)
                {
                    self.triggers[t].state = TriggerState::Firing;
                    self.fire(t, bx, by);
                    let kill = self.triggers[t].kill;
                    if kill > -1 {
                        self.kill(kill as usize);
                    }
                }
                continue;
            }
            // `CARWAIT_TRIG`'s own check: the car its second number names
            // has stood still on screen for more than `CARWAIT_FRAMES`
            // frames running, he not at its wheel (DOSBox-X,
            // docs/M6B_PROBES.md, CARWAIT_TRIG). Its place plays no part.
            // `CARSTUCK_TRIG`'s is the same with the car on a block with no
            // road arrows: a still car on the road never counts (DOSBox-X,
            // docs/M6B_PROBES.md, CARSTUCK_TRIG; AmiGTA1's `car_still`).
            if matches!(kind, TYPE_CARWAIT_TRIG | TYPE_CARSTUCK_TRIG) {
                if self.carwait_check(t, w, kind == TYPE_CARSTUCK_TRIG) {
                    self.triggers[t].state = TriggerState::Firing;
                    self.fire(t, bx, by);
                    let kill = self.triggers[t].kill;
                    if kill > -1 {
                        self.kill(kill as usize);
                    }
                }
                continue;
            }
            // `MOVING_TRIG_HIRED`'s own check: his block is within its
            // radius of the car its `ENABLE` gave it, wherever its own
            // place is (DOSBox-X, docs/M6B_PROBES.md, MOVING_TRIG_HIRED).
            // With no car, before the car is made, once it is gone and
            // while he drives it, it waits. A `MOVING_TRIG` is the same
            // (docs/M6B_PROBES.md, MOVING_TRIG).
            if matches!(kind, TYPE_MOVING_TRIG_HIRED | TYPE_MOVING_TRIG) {
                if state == TriggerState::Armed
                    && self.triggers[t].line > -1
                    && self
                        .watched_car_block(t, w)
                        .is_some_and(|(cx, cy)| near([cx, cy, 0], self.triggers[t].radius, bx, by))
                {
                    self.triggers[t].state = TriggerState::Firing;
                    self.fire(t, bx, by);
                    let kill = self.triggers[t].kill;
                    if kill > -1 {
                        self.kill(kill as usize);
                    }
                }
                continue;
            }
            // `CARTRIGGER`'s own check: he is at the wheel of the car its
            // second number names. That number sits in the radius, so the
            // block test that follows reaches across the map from the
            // car's own block (every stock one stands on it).
            if kind == TYPE_CARTRIGGER && !self.drives_car(self.triggers[t].radius, w) {
                continue;
            }
            // `CORRECT_CAR_TRIG`'s own check: he is at the wheel of the car
            // its third number names; the block test that follows is his
            // block, which is the car's (AmiGTA1's `watch_tick`).
            if kind == TYPE_CORRECT_CAR_TRIG && !self.drives_car(self.triggers[t].arg, w) {
                continue;
            }
            // `CORRECT_MOD_TRIG`'s own check, in two steps. Armed, it goes
            // firing when he drives any car into its square; firing, it
            // starts its line once the car at his wheel is the model its
            // third number names, in its square or not. In the wrong car
            // it stays firing until `DISABLE` and `ENABLE` re-arm it
            // (DOSBox-X, docs/M6B_PROBES.md, CORRECT_MOD_TRIG). On foot it
            // waits.
            if kind == TYPE_CORRECT_MOD_TRIG && car.is_none() {
                continue;
            }
            // The type's own check. `MPHONES` skips
            // a driver of model 47, and puts back a trigger still firing from
            // the frame before (its start waited), skipping it this frame.
            if kind == TYPE_MPHONES {
                let mut skip = car == Some(MPHONES_IGNORES_MODEL);
                if state == TriggerState::Firing {
                    self.triggers[t].state = TriggerState::Armed;
                    skip = true;
                }
                if skip {
                    continue;
                }
            }
            // `DUM_MISSION_TRIG` measures from the car its third number
            // names, not from him (DOSBox-X, docs/M6B_PROBES.md, SENDTO).
            // Before the car is made, once it is gone, and while he drives
            // it (AmiGTA1; not measured), it waits.
            let (ax, ay) = if kind == TYPE_DUM_MISSION_TRIG {
                match self.watched_car_block(t, w) {
                    Some(at) => at,
                    None => continue,
                }
            } else {
                (bx, by)
            };
            let trig = &self.triggers[t];
            if trig.state == TriggerState::Armed && near(trig.block, trig.radius, ax, ay) {
                if trig.delay > 0 {
                    // The original counts the delay down; not yet specified, and none
                    // of these types has one.
                    self.triggers[t].state = TriggerState::Waiting;
                    continue;
                }
                self.triggers[t].state = TriggerState::Firing;
            }
            // A trigger left firing runs its case every frame, in range or
            // not.
            if self.triggers[t].state != TriggerState::Firing {
                continue;
            }
            if kind == TYPE_CORRECT_MOD_TRIG && car.map(i32::from) != Some(self.triggers[t].arg) {
                continue;
            }
            self.fire(t, bx, by);
            // The kill link (`SET_KILLTRIG`): that process ends too.
            let kill = self.triggers[t].kill;
            if kill > -1 {
                self.kill(kill as usize);
            }
        }
    }

    /// `DAMAGE_TRIG`'s test (AmiGTA1's `GTA_DECL_DAMAGE_TRIG`): it latches
    /// on to the car he drives when it comes within its square, lets go
    /// if that car leaves it, and is met when the car is written off
    /// there. The car may be the model car (DOSBox-X, `model_car.probe`).
    fn damage_check(&mut self, t: usize, w: &dyn ScriptWorld, (bx, by): (i32, i32)) -> bool {
        let (block, radius) = (self.triggers[t].block, self.triggers[t].radius);
        let Some(&car) = self.damage_latch.get(&t) else {
            if let Some(car) = w.player_car()
                && near(block, radius, bx, by)
            {
                self.damage_latch.insert(t, car);
            }
            return false;
        };
        let inside = w
            .car_pos(car)
            .is_some_and(|(x, y)| near(block, radius, x >> 22, y >> 22));
        if !inside {
            self.damage_latch.remove(&t);
            return false;
        }
        if w.car_health(car) > 0 {
            return false;
        }
        self.damage_latch.remove(&t);
        true
    }

    /// A firing trigger's case, by type.
    fn fire(&mut self, t: usize, bx: i32, by: i32) {
        let trig = self.triggers[t].clone();
        match trig.kind {
            // Its line starts, which marks it started.
            TYPE_TRIGGER
            | TYPE_CARTRIGGER
            | TYPE_DUM_MISSION_TRIG
            | TYPE_CORRECT_MOD_TRIG
            | TYPE_CORRECT_CAR_TRIG
            | TYPE_CARDESTROY_TRIG
            | TYPE_DAMAGE_TRIG
            | TYPE_ALT_DAMAGE_TRIG
            | TYPE_GUN_TRIG
            | TYPE_GUN_SCREEN_TRIG
            | TYPE_CARWAIT_TRIG
            | TYPE_CARSTUCK_TRIG
            | TYPE_DUM_PED_BLOCK_TRIG
            | TYPE_PEDCAR_TRIG
            // AmiGTA1 makes a `CARBOMB_TRIG` a one-shot, disabled and
            // unlinked; every stock line `DISABLE`s its own trigger
            // first, so the two play the same.
            | TYPE_CARBOMB_TRIG => self.fire_start(t),
            // It starts no line, and its car is not sent anywhere: in
            // DOSBox-X the car drove on as traffic, about half a second
            // behind, and the rest of the traffic changed (its other effect
            // is not decoded). It is spent until an `ENABLE`
            // (docs/M6B_PROBES.md, MOVING_TRIG_HIRED).
            TYPE_MOVING_TRIG_HIRED | TYPE_MOVING_TRIG => {
                self.triggers[t].state = TriggerState::Started;
                self.log.push(format!(
                    "mission: trigger {}: he comes near car {}",
                    self.decls[trig.decl].label, trig.arg
                ));
            }
            // Not while a phone rings or the phone lock is on; it
            // stays firing, and the check puts it back next frame.
            TYPE_MPHONES => {
                if self.ringing || self.phone_lock {
                    return;
                }
                self.fire_start(t);
                self.triggers[t].state = TriggerState::Started;
            }
            // Inside its radius but outside 3 blocks, it re-arms
            // the phone trigger it names if that has started. It never stops
            // firing, so this runs every frame from the first time he comes
            // near until a `DISABLE`.
            TYPE_PHONE_TOGG => {
                if !near(trig.block, trig.radius, bx, by)
                    || near(trig.block, PHONE_TOGG_INNER, bx, by)
                {
                    return;
                }
                let Some(phone) = usize::try_from(trig.line)
                    .ok()
                    .filter(|&p| p < self.triggers.len())
                else {
                    return;
                };
                if self.triggers[phone].state == TriggerState::Started {
                    self.triggers[phone].state = TriggerState::Armed;
                    self.log.push(format!(
                        "mission: trigger {} re-arms trigger {}",
                        self.decls[trig.decl].label, self.decls[self.triggers[phone].decl].label
                    ));
                }
            }
            _ => {}
        }
    }

    /// Start a trigger's line with the player as parent.
    ///
    /// A kill frenzy's line does not start while a job runs: its trigger is
    /// disabled instead, so that frenzy is lost for the rest of the level.
    /// The crate's weapon is the world's, so he still gets it. This is the
    /// owner's ruling (2026-12-04), not a measurement: the scripts have no
    /// such check, so it would be the engine's.
    fn fire_start(&mut self, t: usize) {
        let (line, decl) = (self.triggers[t].line, self.triggers[t].decl);
        if self.mission_active() && self.frenzy_line(line) {
            self.triggers[t].state = TriggerState::Disabled;
            self.log.push(format!(
                "mission: trigger {} would start kill frenzy {line} during a job: lost",
                self.decls[decl].label
            ));
            return;
        }
        match self.start(PLAYER_SLOT, t as i32, line) {
            Some(slot) => self.log.push(format!(
                "mission: trigger {} starts line {line} in slot {slot}",
                self.decls[decl].label
            )),
            None => self.log.push(format!(
                "mission: trigger {} has no free slot for line {line}",
                self.decls[decl].label
            )),
        }
    }

    /// Mark the trigger started, then take the first
    /// free slot from 4. With none free the start fails and the trigger
    /// stays used up.
    fn start(&mut self, parent: i32, trigger: i32, label: i32) -> Option<usize> {
        if trigger > -1 {
            self.trigger_set(trigger, TriggerState::Started);
        }
        let slot = (FIRST_SCRIPT_SLOT..SLOTS).find(|&s| !self.procs[s].in_use)?;
        let Proc { keep, x2, .. } = self.procs[slot];
        self.procs[slot] = Proc {
            in_use: true,
            cmd: self.cmd_index(label),
            state: 1,
            trigger,
            parent,
            // The keep class and the second counter are not set here: a slot
            // freed without clearing them hands the old ones on (a start
            // writes neither).
            keep,
            x2,
        };
        self.jobs &= !(1 << slot);
        Some(slot)
    }

    /// Is a job running: a process on a line an answered phone took (or
    /// one it kicked off), not itself a frenzy's?
    pub fn mission_active(&self) -> bool {
        self.procs
            .iter()
            .enumerate()
            .any(|(s, p)| p.in_use && p.keep != 2 && self.jobs & (1 << s) != 0)
    }

    /// Does the line at `label` start a kill frenzy? Its own path is
    /// followed (the next command, or p2 where p2 names one, which is how a
    /// `KICKSTART` carries on) for a few commands, looking for
    /// `KF_PROCESS`: NYC's `9000 DISABLE` → `9001 KF_PROCESS`,
    /// MIAMI's `600 DISABLE` → `602 KICKSTART 603 637` → `637`.
    pub fn frenzy_line(&self, label: i32) -> bool {
        let Some(&first) = self.cmd_labels.get(&label) else {
            return false;
        };
        let mut i = first;
        for _ in 0..FRENZY_LINE_STEPS {
            let Some(c) = self.cmds.get(i) else {
                return false;
            };
            match c.op {
                Some(Op::KfProcess) => return true,
                None | Some(Op::End | Op::Reset | Op::ResetWithBriefs | Op::ResetKf) => {
                    return false;
                }
                Some(_) => {}
            }
            i = match c.p[1] {
                0 => i + 1,
                to if to < 0 => return false,
                to => match self.cmd_labels.get(&to) {
                    Some(&n) => n,
                    None => return false,
                },
            };
        }
        false
    }

    /// Start, disable or arm trigger `t`. Outside the records the original stops the
    /// game (start and disable) or writes past them (arm).
    fn trigger_set(&mut self, t: i32, state: TriggerState) -> bool {
        match usize::try_from(t)
            .ok()
            .and_then(|t| self.triggers.get_mut(t))
        {
            Some(trig) => {
                trig.state = state;
                true
            }
            None => false,
        }
    }

    fn start_kick_child(&mut self, caller: usize, label: i32) -> Option<usize> {
        let child = self.start(self.root(caller) as i32, -1, label)?;
        if label == 0 {
            self.procs[child].cmd = self.procs[caller].cmd + 1;
        }
        self.procs[child].keep = self.procs[caller].keep;
        self.jobs |= ((self.jobs >> caller) & 1) << child;
        Some(child)
    }

    fn kick_record(&mut self, label: i32) -> Option<&mut [i32; KICK_SLOTS]> {
        let cmd = &self.cmds[*self.cmd_labels.get(&label)?];
        if cmd.op != Some(Op::Kickstart) {
            return None;
        }
        self.kicks.get_mut(usize::try_from(cmd.p[3]).ok()?)
    }

    /// Older VM saves complemented a recorded slot when a new process reused it.
    fn recorded_slot(child: i32) -> Option<usize> {
        if child == -1 {
            return None;
        }
        let slot = if child < 0 { !child } else { child } as usize;
        (slot < SLOTS).then_some(slot)
    }

    /// Take one child from the named KICKSTART. Its first child is selector 1.
    fn take_kick_child(&mut self, label: i32, selector: i32) -> Option<usize> {
        if !(1..=SELECTABLE_CHILDREN as i32).contains(&selector) {
            return None;
        }
        let record = self.kick_record(label)?;
        let child = std::mem::replace(&mut record[(selector - 1) as usize], -1);
        let slot = Self::recorded_slot(child)?;
        self.procs.get(slot)?.in_use.then_some(slot)
    }

    /// SET_KILLTRIG copies a slot now, even if another process will occupy it
    /// when the trigger fires. Reading the kick record leaves its entries intact.
    fn kill_trigger_target(&self, launcher: i32, selector: i32) -> i32 {
        if !(1..=SELECTABLE_CHILDREN as i32).contains(&selector) {
            return -1;
        }
        let Some(cmd) = self.cmd_labels.get(&launcher).map(|&i| &self.cmds[i]) else {
            return -1;
        };
        if cmd.op != Some(Op::Kickstart) {
            return -1;
        }
        // A never-run KICKSTART with p4 = -1 selected the player's process
        // in the DOS original. An empty entry in an allocated record clears the link.
        if cmd.p[3] == -1 {
            return PLAYER_SLOT;
        }
        self.kicks
            .get(cmd.p[3] as usize)
            .and_then(|record| Self::recorded_slot(record[(selector - 1) as usize]))
            .map_or(-1, |slot| slot as i32)
    }

    /// End a process, re-arming its trigger.
    fn kill(&mut self, slot: usize) {
        let Some(p) = self.procs.get(slot).copied() else {
            return;
        };
        if p.trigger != -1 {
            self.trigger_set(p.trigger, TriggerState::Armed);
        }
        self.procs[slot] = Proc {
            trigger: 0,
            ..Proc::FREE
        };
    }

    /// The loop `RESET` and an answered `MPHONE` share: every process in
    /// slots 3 to 31 ends, re-arming its trigger, except this one, those
    /// waiting on `MPHONE`, and keep classes 1 and 2.
    fn end_others(&mut self, slot: usize) {
        for s in 3..SLOTS {
            let p = self.procs[s];
            if s == slot || !p.in_use || matches!(p.keep, 1 | 2) {
                continue;
            }
            if self.cmds.get(p.cmd).and_then(|c| c.op) == Some(Op::Mphone) {
                continue;
            }
            self.kill(s);
        }
        if !self
            .procs
            .iter()
            .any(|p| p.in_use && self.cmds.get(p.cmd).and_then(|c| c.op) == Some(Op::Park))
        {
            self.park_car = None;
        }
    }

    /// Release temporary mission cars to traffic, including a car the player
    /// has taken. Fleet serials remain stable for scheduled removal events.
    fn clean_up(&mut self, w: &mut dyn ScriptWorld) {
        self.bank_alarms.fill(None);
        // The temporary go with their cars too.
        let temporary = |label: &i32, decls: &[Decl], labels: &BTreeMap<i32, usize>| {
            labels.get(label).is_some_and(|&i| decls[i].flag == 0)
        };
        let (decls, labels) = (&self.decls, &self.decl_labels);
        self.boarding.retain(|l, _| !temporary(l, decls, labels));
        self.passengers.retain(|l, _| !temporary(l, decls, labels));
        for serial in self.temporary_peds.drain(..) {
            w.ped_remove(serial);
        }
        for (index, d) in self.decls.iter_mut().enumerate() {
            if d.flag == 0 && d.kind == Some(DeclKind::Car) && d.handle >= 0 {
                if !self.car_aliases.remove(&index)
                    && let Some(&car) = self.cars.get(d.handle as usize)
                {
                    self.seated_police.remove(&car);
                    w.car_unmark(car);
                }
                d.handle = -1;
            }
        }
        // TELEPHONE is the object kind the loader currently creates. Keep
        // permanent phones addressable when a temporary one leaves the table.
        for i in 0..self.decls.len() {
            let d = &self.decls[i];
            if d.kind == Some(DeclKind::Telephone) && d.flag == 0 && d.handle >= 0 {
                let handle = d.handle;
                self.decls[i].handle = -1;
                self.phones.swap_remove(handle as usize);
                let moved = self.phones.len() as i32;
                if let Some(owner) = self
                    .decls
                    .iter_mut()
                    .find(|d| d.kind == Some(DeclKind::Telephone) && d.handle == moved)
                {
                    owner.handle = handle;
                }
            }
        }
        // Every trigger without its declaration's flag is disabled.
        for t in &mut self.triggers {
            if t.flag == 0 {
                t.state = TriggerState::Disabled;
            }
        }
        // Every door without one is shut and turned off.
        for d in &mut self.doors {
            if d.flag == 0 {
                d.state = DoorState::Shut;
                d.on = false;
            }
        }
        // The arrows go out (the red one too: not measured).
        self.arrow = None;
        self.red_arrow = None;
        self.drive_by = false;
        // The drop-offs without the flag are taken away.
        // DOSBox-X showed unflagged `OBJECT` declarations survive `RESET`.
        let (decls, labels) = (&self.decls, &self.decl_labels);
        self.drops.retain(|o| !temporary(&o.label, decls, labels));
    }

    /// The root of a process's chain: the player who is paid.
    fn root(&self, slot: usize) -> usize {
        let mut s = slot;
        for _ in 0..SLOTS {
            match usize::try_from(self.procs[s].parent) {
                Ok(p) if p < SLOTS => s = p,
                _ => break,
            }
        }
        s
    }

    /// Pay `p5` to the root player.
    fn pay(&mut self, slot: usize, w: &mut dyn ScriptWorld) {
        let p5 = self.cmds[self.procs[slot].cmd].p[4];
        if p5 > 0 && self.root(slot) == PLAYER_SLOT as usize {
            w.pay(p5);
        }
    }

    /// Move on after success (`p2`) or failure (`p3`).
    fn advance(&mut self, slot: usize, to: i32) -> Step {
        let cur = self.procs[slot].cmd;
        if to < 0 {
            self.procs[slot].in_use = false;
        }
        self.procs[slot].state = 1;
        if to == -1 {
            self.kill(slot);
            return Step::Moved;
        }
        self.procs[slot].cmd = if to == 0 { cur + 1 } else { self.cmd_index(to) };
        Step::Moved
    }

    fn success(&mut self, slot: usize) -> Step {
        let p2 = self.cmds[self.procs[slot].cmd].p[1];
        self.advance(slot, p2)
    }

    fn failure(&mut self, slot: usize) -> Step {
        let p3 = self.cmds[self.procs[slot].cmd].p[2];
        self.advance(slot, p3)
    }

    /// Pay `p5`, then take `p2`: most commands' success path.
    fn paid(&mut self, slot: usize, w: &mut dyn ScriptWorld) -> Step {
        self.pay(slot, w);
        self.success(slot)
    }

    /// The timeout shared by `LOCATE`, `GOTO`, `IS_POWERUP_DONE`, `STEAL` and
    /// `DESTROY`. Arriving, the state becomes p4 + 5, or 0 when p4 is not
    /// above 0.
    fn arm_timeout(&mut self, slot: usize, p4: i32) {
        if self.procs[slot].state == 1 {
            self.procs[slot].state = if p4 > 0 {
                (p4 as u16).wrapping_add(5)
            } else {
                0
            };
        }
    }

    /// One frame of the timeout: the state, a signed word there, counts
    /// down while above 5. True on the frame it reaches 5, p4 frames after
    /// arriving (that frame included); never with no p4.
    fn timeout_over(&mut self, slot: usize) -> bool {
        let state = self.procs[slot].state as i16;
        if state > 5 {
            self.procs[slot].state -= 1;
            return state - 1 == 5;
        }
        false
    }

    /// Only a CAR's handle is an index into the VM's fleet. Other
    /// declarations can store model numbers or object handles in that field.
    /// Is he at the wheel of the car `label` names (a `CARTRIGGER`'s
    /// radius, a `CORRECT_CAR_TRIG`'s third number)? Not while that car
    /// does not exist yet or is gone.
    fn drives_car(&self, label: i32, w: &dyn ScriptWorld) -> bool {
        self.bound_car(self.decl_index(label))
            .is_some_and(|i| w.player_car() == Some(self.cars[i]))
    }

    /// Has the car `label` names a bomb in it, of any kind: the bomb
    /// shop's, armed or not, or a `SETBOMB`'s?
    fn car_bombed(&self, label: i32, w: &dyn ScriptWorld) -> bool {
        self.bound_car(self.decl_index(label))
            .is_some_and(|i| w.export_bombed(self.cars[i]))
    }

    /// Is `label` a trigger-making declaration whose trigger is disabled?
    /// `SENDTO` sends no car there (DOSBox-X, docs/M6B_PROBES.md, SENDTO).
    fn place_disabled(&self, label: i32) -> bool {
        let Some(d) = self.decls.get(self.decl_index(label)) else {
            return false;
        };
        let makes_trigger =
            d.kind == Some(DeclKind::PhoneTogg) || d.kind.and_then(trigger_type).is_some();
        makes_trigger
            && usize::try_from(d.handle)
                .ok()
                .and_then(|h| self.triggers.get(h))
                .is_some_and(|t| t.state == TriggerState::Disabled)
    }

    /// `CARDESTROY_TRIG` `t`'s test: the car it watches stands written off
    /// inside its square, edge included. Not before the car is made, once
    /// it is gone, or while he is at its wheel.
    fn watched_car_wrecked_in_square(&self, t: usize, w: &dyn ScriptWorld) -> bool {
        let trig = &self.triggers[t];
        self.watched_car_block(t, w)
            .is_some_and(|(x, y)| near(trig.block, trig.radius, x, y))
            && self
                .bound_car(self.decl_index(trig.arg))
                .is_some_and(|i| w.car_health(self.cars[i]) <= 0)
    }

    /// `GUN_SCREEN_TRIG` `t`'s test: the man it watches is made, alive,
    /// and on screen, where [`Self::target_pixels`] reads him (his car's
    /// place while he sits in one), by `GENERAL_ONSCREEN`'s view test.
    fn watched_ped_on_screen(&self, t: usize, w: &dyn ScriptWorld) -> bool {
        let label = self.triggers[t].arg;
        let Some(d) = self.decls.get(self.decl_index(label)) else {
            return false;
        };
        let alive = self.seat_of(d.label).is_some()
            || self
                .ped_serials
                .get(&d.label)
                .is_some_and(|&serial| !w.ped_dead(serial));
        alive
            && self
                .target_pixels(label, w)
                .is_some_and(|[x, y, _]| w.player_view().shows(x, y))
    }

    /// Does the man `PEDCAR_TRIG` `t` names sit in the car its
    /// declaration's third number names, at the wheel or as a passenger?
    /// AmiGTA1 has one "in a car" flag for both; a passenger counting is a
    /// guess, as no stock one has one.
    fn pedcar_seated(&self, t: usize, w: &dyn ScriptWorld) -> bool {
        let trig = &self.triggers[t];
        let Some(&car_label) = self.decls[trig.decl].nums.get(2) else {
            return false;
        };
        let Some(car) = self.bound_car(self.decl_index(car_label)) else {
            return false;
        };
        self.occupied_seat(trig.arg, w) == Some(self.cars[car])
    }

    /// The block of the man `DUM_PED_BLOCK_TRIG` `t` watches: his car's
    /// while he sits in one (AmiGTA1's `live_pos`), otherwise his own while
    /// he is made and alive. `None` before he is made and once he is dead
    /// or gone: unlike [`Self::target_pixels`], never his declaration's.
    fn watched_ped_block(&self, t: usize, w: &dyn ScriptWorld) -> Option<(i32, i32)> {
        let d = self.decls.get(self.decl_index(self.triggers[t].arg))?;
        if let Some(car) = self.occupied_seat(d.label, w) {
            return w.car_pos(car).map(|(x, y)| (x >> 22, y >> 22));
        }
        if d.kind != Some(DeclKind::Ped) {
            return None;
        }
        let serial = *self.ped_serials.get(&d.label)?;
        if w.ped_dead(serial) {
            return None;
        }
        let [x, y, _] = w.ped_pos(usize::try_from(d.handle).ok()?)?;
        Some((x >> 22, y >> 22))
    }

    /// `CARWAIT_TRIG` (or, `off_road`, `CARSTUCK_TRIG`) `t`'s count
    /// (AmiGTA1's `watch_tick`): while it is armed, one more for each frame
    /// its car stands still on screen (and off the road), back to none the
    /// frame it does not. Met on the frame the count passes
    /// `CARWAIT_FRAMES`, which starts again.
    fn carwait_check(&mut self, t: usize, w: &dyn ScriptWorld, off_road: bool) -> bool {
        if self.triggers[t].state != TriggerState::Armed || !self.watched_car_waits(t, w, off_road)
        {
            self.carwait_still.remove(&t);
            return false;
        }
        let n = self.carwait_still.entry(t).or_insert(0);
        *n += 1;
        if *n <= CARWAIT_FRAMES {
            return false;
        }
        self.carwait_still.remove(&t);
        true
    }

    /// Does the car `CARWAIT_TRIG` `t` watches stand still on screen? Not
    /// before it is made, once it is gone, or while he drives it. Parked
    /// or sent, a wreck or whole, any still car counts (DOSBox-X fired one
    /// on a parked car never sent; AmiGTA1's `car_still`). With `off_road`,
    /// only on a block with no road arrows.
    fn watched_car_waits(&self, t: usize, w: &dyn ScriptWorld, off_road: bool) -> bool {
        let Some(i) = self.bound_car(self.decl_index(self.triggers[t].arg)) else {
            return false;
        };
        let car = self.cars[i];
        w.player_car() != Some(car)
            && w.car_still(car)
            && (!off_road || w.car_off_road(car))
            && w.car_pos(car)
                .is_some_and(|(x, y)| w.player_view().shows(x >> 16, y >> 16))
    }

    /// The block of the car `DUM_MISSION_TRIG`, `CARDESTROY_TRIG`,
    /// `MOVING_TRIG_HIRED` or `MOVING_TRIG` `t` watches: `None` before it
    /// is made, once it is gone, or while he drives it.
    fn watched_car_block(&self, t: usize, w: &dyn ScriptWorld) -> Option<(i32, i32)> {
        let car = self.cars[self.bound_car(self.decl_index(self.triggers[t].arg))?];
        if w.player_car() == Some(car) {
            return None;
        }
        // The original's pixels, 16.16; 64 to a block.
        let (x, y) = w.car_pos(car)?;
        Some((x >> 22, y >> 22))
    }

    fn bound_car(&self, index: usize) -> Option<usize> {
        let d = self.decls.get(index)?;
        if d.kind != Some(DeclKind::Car) {
            return None;
        }
        usize::try_from(d.handle)
            .ok()
            .filter(|&i| i < self.cars.len())
    }

    /// Make declaration `d`'s car, of model `model`, where it stands and
    /// facing its second number; the declaration then names the car.
    /// `None` when the world made none.
    fn make_car(&mut self, d: usize, model: i32, w: &mut dyn ScriptWorld) -> Option<u64> {
        let decl = &self.decls[d];
        let turn = decl.nums.get(1).copied().unwrap_or(0);
        let car = w.car_on(model, decl.pos, turn)?;
        self.cars.push(car);
        self.decls[d].handle = (self.cars.len() - 1) as i32;
        self.decls[d].kind = Some(DeclKind::Car);
        Some(car)
    }

    /// The test `IS_GOAL_DEAD` and `DESTROY` share (AmiGTA1's `ped_dead`
    /// and `car_dead`): is `label`'s goal dead or gone? The player with no health left; a
    /// spawned pedestrian dead or gone; a driver bound by `GET_DRIVER_INFO`,
    /// who has no pool slot while seated, once his car is written off or
    /// gone; a bound car written off or gone. Anything nothing has bound (an
    /// unspawned `FUTURECAR` or `FUTUREPED`, a `TARGET`, `TRIGGER` or
    /// `DUMMY`) still stands, as `IS_GOAL_DEAD` gives every other kind 100.
    fn destroyed(&self, label: i32, w: &dyn ScriptWorld) -> bool {
        let index = self.decl_index(label);
        let Some(d) = self.decls.get(index) else {
            return false;
        };
        match d.kind {
            Some(DeclKind::Player) => w.player_health() == 0,
            Some(DeclKind::Ped) => {
                if let Some(car) = self.seat_of(d.label) {
                    w.car_health(car) == 0
                } else {
                    self.ped_serials
                        .get(&d.label)
                        .is_some_and(|&serial| w.ped_dead(serial))
                }
            }
            _ => self.bound_car(index).is_some_and(|i| {
                self.expl_ped_cars.contains(&self.cars[i]) || w.car_health(self.cars[i]) == 0
            }),
        }
    }

    /// `IS_GOAL_DEAD`'s `p4`: did declaration `killer` deal `label`'s
    /// death? Only a made pedestrian is asked, so the player and cars pass.
    /// The killer is the player or a made pedestrian on foot. Nothing keeps
    /// who wrecked a seated driver's car, so his death never matches, and
    /// neither does a killer nothing has bound.
    fn killed_by(&self, label: i32, killer: i32, w: &dyn ScriptWorld) -> bool {
        let Some(d) = self.decls.get(self.decl_index(label)) else {
            return true;
        };
        if d.kind != Some(DeclKind::Ped) {
            return true;
        }
        if self.seat_of(d.label).is_some() {
            return false;
        }
        let Some(&serial) = self.ped_serials.get(&d.label) else {
            return false;
        };
        let by = match self.decls.get(self.decl_index(killer)) {
            Some(k) if k.kind == Some(DeclKind::Player) => Killer::Player,
            Some(k) if k.kind == Some(DeclKind::Ped) && self.seat_of(k.label).is_none() => {
                match self.ped_serials.get(&k.label) {
                    Some(&s) => Killer::Ped(s),
                    None => return false,
                }
            }
            _ => return false,
        };
        w.ped_killer(serial) == Some(by)
    }

    /// One command for one process.
    fn step(&mut self, slot: usize, w: &mut dyn ScriptWorld) {
        let ci = self.procs[slot].cmd;
        let Some(c) = self.cmds.get(ci) else {
            self.wait_on(ci, "a command past the last one");
            return;
        };
        let (op, p) = (c.op, c.p);
        self.cur_x2 = self.procs[slot].x2;
        let outcome = match op {
            None => match LondonOp::from_name(&c.name) {
                Some(op) => self.run_london(op, p, slot, w),
                None => Step::Wait(
                    "a command the original cannot read (an unknown name, or a sixth number): it stops here (error -182)",
                ),
            },
            Some(op) => self.run(op, p, slot, ci, w),
        };
        // The counter goes back to the slot after every command.
        self.procs[slot].x2 = self.cur_x2;
        if let Step::Wait(why) = outcome {
            self.wait_on(ci, why);
        }
    }

    /// London's own commands (`LondonOp`).
    fn run_london(
        &mut self,
        op: LondonOp,
        p: [i32; 5],
        slot: usize,
        w: &mut dyn ScriptWorld,
    ) -> Step {
        let p1 = p[0];
        match op {
            // RED_ARROWCAR car: the red arrow (the one `RED_ARROW` makes and
            // `RED_ARROW_OFF` takes away; `ARROW_OFF` leaves it) follows the
            // car, beside the plain arrow, as `ARROWCAR` makes it. Moving it
            // to another car moves it (DOSBox-X, `gta8_uk.exe`,
            // docs/M6B_PROBES.md, RED_ARROWCAR). Pays p5, takes p2.
            LondonOp::RedArrowcar => {
                let index = self.decl_index(p1);
                if let Some(car) = self.bound_car(index) {
                    let (target, at, from) = self
                        .red_arrow
                        .map_or(([0; 3], None, (0, 0)), |a| (a.target, a.at, a.from));
                    self.red_arrow = Some(Arrow {
                        follows: Follows::Car(car),
                        target,
                        ease: 0,
                        at,
                        from,
                    });
                    self.log.push(format!("mission: red arrow at car {p1}"));
                }
                self.paid(slot, w)
            }
            LondonOp::PlayerDriveBy | LondonOp::PlayerDriveByOff => {
                self.drive_by = op == LondonOp::PlayerDriveBy;
                self.paid(slot, w)
            }
        }
    }

    fn wait_on(&mut self, ci: usize, why: &str) {
        if !self.waiting.insert(ci) {
            return;
        }
        let (label, name, line) = self
            .cmds
            .get(ci)
            .map_or((-1, "?", 0), |c| (c.label, c.name.as_str(), c.source_line));
        self.log.push(format!(
            "mission: [{}] line {line}: {label} {name} waits: {why}",
            self.section
        ));
    }

    fn run(
        &mut self,
        op: Op,
        p: [i32; 5],
        slot: usize,
        ci: usize,
        w: &mut dyn ScriptWorld,
    ) -> Step {
        let [p1, _p2, _p3, p4, p5] = p;
        match op {
            // The empty case: the process stays on it.
            Op::Donowt | Op::Driveon | Op::Unused122 | Op::Unused123 => Step::Stay,
            Op::End => {
                self.kill(slot);
                self.log
                    .push(format!("mission: the chapter ends with result {p1}"));
                w.end_chapter(p1, self.cmds[ci].label);
                Step::Moved
            }
            Op::MissionEnd => {
                w.mission_done(self.cmds[ci].label);
                self.paid(slot, w)
            }
            // The count lives in the command's own p3. The first frame
            // loads it from p4; each later one counts it down, and the one that
            // reaches 0 pays and moves on: p4 + 1 frames in all.
            Op::Survive => {
                if self.procs[slot].state == 1 {
                    self.cmds[ci].p[2] = p4;
                    self.procs[slot].state += 1;
                    return Step::Stay;
                }
                self.cmds[ci].p[2] -= 1;
                if self.cmds[ci].p[2] > 0 {
                    return Step::Stay;
                }
                self.paid(slot, w)
            }
            // Once a game. It marks p1's trigger started, puts sound
            // 0 on the timed queue for ten frames on, and
            // moves on by p2 without pay; a later process stays on it for good.
            Op::Startup => {
                if self.started {
                    return Step::Stay;
                }
                let t = self.decls[self.decl_index(p1)].handle;
                if !self.trigger_set(t, TriggerState::Started) {
                    return Step::Wait("STARTUP names no trigger: the original stops here");
                }
                self.schedule(STARTUP_SOUND_FRAMES, Event::StartupSound);
                let s = self.success(slot);
                self.started = true;
                s
            }
            // A child at p1 (at the next command when p1 is 0), its
            // parent the root player, its keep class this one's. This process
            // moves on by p2 without pay. Its children go in a record whose
            // index it writes into its own p4, and its slot into its p5.
            Op::Kickstart => {
                let child = self.start_kick_child(slot, p1);
                let s = self.success(slot);
                let mut rec = [-1; KICK_SLOTS];
                rec[0] = child.map_or(-1, |c| c as i32);
                self.kicks.push(rec);
                self.cmds[ci].p[3] = (self.kicks.len() - 1) as i32;
                self.cmds[ci].p[4] = slot as i32;
                s
            }
            Op::NextKick => {
                // Start even when the launcher has no record or its entries are full.
                if let Some(child) = self.start_kick_child(slot, p1)
                    && let Some(record) = self.kick_record(p4)
                    && let Some(entry) =
                        record[..SELECTABLE_CHILDREN].iter_mut().find(|e| **e == -1)
                {
                    *entry = child as i32;
                }
                self.success(slot)
            }
            // Keep class 1, then pay and move on.
            Op::KeepThisProc => {
                self.procs[slot].keep = 1;
                self.paid(slot, w)
            }
            // The KICKSTART at p1's record; each child it holds ends
            // (re-arming its trigger) and the record empties. GTA's scripts
            // give it no p5, so whether it pays is moot.
            Op::KillSideProc => {
                let ks = self.cmd_index(p1);
                let rec = self.cmds.get(ks).map_or(-1, |c| c.p[3]);
                if let Some(r) = usize::try_from(rec).ok().filter(|&r| r < self.kicks.len()) {
                    for k in 0..KICK_SLOTS {
                        let child = self.kicks[r][k];
                        if let Some(c) = Self::recorded_slot(child) {
                            self.kill(c);
                        }
                        self.kicks[r][k] = -1;
                    }
                }
                self.success(slot)
            }
            Op::KillProcess => {
                let Some(record) = self.kick_record(p1) else {
                    return Step::Wait("KILL_PROCESS needs a KICKSTART that has run");
                };
                let children = std::mem::replace(record, [-1; KICK_SLOTS]);
                self.pay(slot, w);
                for target in children.into_iter().filter_map(Self::recorded_slot) {
                    if self.procs[target].in_use {
                        self.kill(target);
                    }
                }
                if self.procs[slot].in_use {
                    self.success(slot)
                } else {
                    Step::Moved
                }
            }
            Op::SetKilltrig => {
                let target = self.kill_trigger_target(p4, p5);
                if let Some(&d) = self.decl_labels.get(&p1)
                    && let Ok(handle) = usize::try_from(self.decls[d].handle)
                    && let Some(t) = self.triggers.get_mut(handle)
                    && t.decl == d
                {
                    t.kill = target;
                }
                self.success(slot)
            }
            Op::KillSpecProc => {
                // Selectors 1–4 pick one recorded child. NYC's selector
                // zero leaves the child running its failure or completion script.
                if let Some(target) = self.take_kick_child(p1, p4) {
                    if target == slot {
                        self.pay(slot, w);
                        self.kill(slot);
                        return Step::Moved;
                    }
                    self.kill(target);
                }
                self.paid(slot, w)
            }
            // p1's trigger disabled, whatever the declaration's kind;
            // this process forgets its own trigger, then pays and moves on.
            Op::Disable => {
                let t = self.decls[self.decl_index(p1)].handle;
                if !self.trigger_set(t, TriggerState::Disabled) {
                    return Step::Wait("DISABLE names no trigger: the original stops here");
                }
                self.procs[slot].trigger = -1;
                self.paid(slot, w)
            }
            // The kind's own enabling, then, for all but the
            // doors and gates, p1's trigger re-armed; then pay and move on.
            Op::Enable => {
                let index = self.decl_index(p1);
                if let Some(d) = self.decls.get(index) {
                    match d.kind {
                        // AmiGTA1 switches these gates on for the normal door scan.
                        Some(
                            DeclKind::Door
                            | DeclKind::Barrier
                            | DeclKind::SpecificBarr
                            | DeclKind::SpecificDoor,
                        ) => {
                            if let Some(door) =
                                self.doors.iter_mut().find(|door| door.decl == index)
                            {
                                door.on = true;
                            }
                        }
                        // ENABLE skips these gates. A gate handle indexes a separate table.
                        Some(
                            DeclKind::BasicBarrier
                            | DeclKind::ModelBarrier
                            | DeclKind::ModelDoor
                            | DeclKind::SpecificDoorBomb,
                        ) => {}
                        // A `MOVING_TRIG_HIRED`'s `ENABLE` also gives it its
                        // car: the record's +8 takes the car's handle, -1
                        // until then (DOSBox-X, docs/M6B_PROBES.md,
                        // MOVING_TRIG_HIRED). A car not made yet gives
                        // none (a guess; every stock one is made first).
                        // A `MOVING_TRIG`'s does the same (DOSBox-X,
                        // docs/M6B_PROBES.md, MOVING_TRIG).
                        Some(DeclKind::MovingTrigHired | DeclKind::MovingTrig) => {
                            let handle = d.handle;
                            if self.trigger_set(handle, TriggerState::Armed) {
                                let t = handle as usize;
                                let car = self.triggers[t].arg;
                                let made = self.bound_car(self.decl_index(car)).is_some();
                                self.triggers[t].line = if made { car } else { -1 };
                            } else {
                                self.log
                                    .push(format!("mission: ENABLE {p1} names no trigger"));
                            }
                        }
                        _ => {
                            let handle = d.handle;
                            if !self.trigger_set(handle, TriggerState::Armed) {
                                self.log
                                    .push(format!("mission: ENABLE {p1} names no trigger"));
                            }
                        }
                    }
                }
                self.paid(slot, w)
            }
            Op::ScoreCheck => {
                if w.score() >= i64::from(p1) {
                    self.paid(slot, w)
                } else {
                    self.failure(slot)
                }
            }
            Op::IncHeads => {
                w.inc_heads(p1);
                self.paid(slot, w)
            }
            Op::DropWantedLevel => {
                w.drop_wanted_level();
                self.paid(slot, w)
            }
            Op::IsPlayerOnTrain => {
                let Some(train) = w.player_train() else {
                    return self.failure(slot);
                };
                if let Some(&d) = self.decl_labels.get(&p1) {
                    self.decls[d].handle = train as i32;
                }
                self.paid(slot, w)
            }
            Op::WreckATrain => {
                if let Some(&d) = self.decl_labels.get(&p1)
                    && let Ok(train) = usize::try_from(self.decls[d].handle)
                {
                    w.wreck_train(train);
                }
                self.paid(slot, w)
            }
            // p1's value against p4.
            Op::Compare => {
                if self.decls[self.decl_index(p1)].handle == p4 {
                    self.paid(slot, w)
                } else {
                    self.failure(slot)
                }
            }
            Op::AddALife => {
                w.add_life();
                self.paid(slot, w)
            }
            // Add one; at p4 or past it (and p4 not negative) pay and
            // take p2, otherwise p3.
            Op::Inccount => {
                let d = self.decl_index(p1);
                self.decls[d].handle += 1;
                if p4 <= -1 || self.decls[d].handle < p4 {
                    self.failure(slot)
                } else {
                    self.paid(slot, w)
                }
            }
            // Take one; above 0 take p3, otherwise pay and take p2.
            Op::Deccount => {
                let d = self.decl_index(p1);
                self.decls[d].handle -= 1;
                if self.decls[d].handle > 0 {
                    self.failure(slot)
                } else {
                    self.paid(slot, w)
                }
            }
            // Text p5 on the mobile; moves on by p2 without pay.
            Op::MobileBrief => {
                self.briefs.push(Brief::Box {
                    icon: BriefKind::Mobile,
                    key: p5,
                });
                self.log.push(format!("mission: brief {p5} (mobile)"));
                self.success(slot)
            }
            // Text p5 (a word) in the brief box with the phone
            // icon; moves on by p2
            // without pay. It reads p1's position and p3 into the
            // interpreter's scratch first, and works a time out of p4, but
            // the brief box uses none of them.
            Op::Brief => {
                let key = i32::from(p5 as i16);
                if key < FIRST_BRIEF_KEY {
                    return Step::Wait("BRIEF of a key below 1000: the original stops here");
                }
                self.briefs.push(Brief::Box {
                    icon: BriefKind::Phone,
                    key,
                });
                self.log.push(format!("mission: brief {key} (phone)"));
                self.success(slot)
            }
            Op::PixelCarOn | Op::ParkedPixelsOn => {
                let index = self.decl_index(p1);
                let Some(d) = self.decls.get(index) else {
                    return Step::Wait("pixel car spawn has no target");
                };
                if d.kind != Some(DeclKind::Target) && !d.pixel_car {
                    return Step::Wait("pixel car spawn needs a pixel target");
                }
                let model = d.nums.first().copied().unwrap_or(0);
                let turn = d.nums.get(1).copied().unwrap_or(0);
                let Some(car) = w.car_on_pixels_with_paint(model, d.pos, turn, p4) else {
                    self.log.push(format!(
                        "mission: {} {p1} made no car of model {model}",
                        op.name()
                    ));
                    return self.failure(slot);
                };
                // A second visit binds a new car. Release the previous one
                // while its serial is still available through the declaration.
                if !self.car_aliases.remove(&index)
                    && let Some(previous) = self.bound_car(index)
                {
                    let previous = self.cars[previous];
                    if w.car_pos(previous) == Some((d.pos[0] << 16, d.pos[1] << 16))
                        && w.player_car() != Some(previous)
                    {
                        w.car_remove(previous);
                    } else {
                        w.car_unmark(previous);
                    }
                }
                if op == Op::PixelCarOn {
                    w.car_driver_in(car);
                }
                self.decls[index].pixel_car = true;
                self.decls[index].kind = Some(DeclKind::Car);
                self.decls[index].handle = self.cars.len() as i32;
                self.cars.push(car);
                self.paid(slot, w)
            }
            // p1's `FUTURECAR` made, a car
            // of its model (+4) turned by its +8 at its block's centre, and
            // marked the mission's with p1. The declaration becomes a `CAR`
            // whose handle is the car. One without a flag also goes on the
            // mission's list of cars for cleanup between jobs. Then pay and take p2.
            // Where no car can be made the original stops (error -78); ours: log it and take p3, the
            // case's own path for no car.
            //
            // CAR_ON makes it the same way with a driver sitting in it: it
            // stays where it is until DUMMYON drives it off, and
            // GET_DRIVER_INFO finds him at once, as [103]'s `5500 CAR_ON
            // 1280` / `5516 GET_DRIVER_INFO 1280` need (DOSBox-X,
            // docs/M6B_PROBES.md, CAR_ON). A player who takes it pulls him
            // out. AmiGTA1 makes it empty, as PARKED_ON.
            // HELL_ON car: `CAR_ON`'s car, with its rider sitting on it, but
            // always of the original's own model 3 (a bike), whatever the
            // `FUTURECAR` says ([1]'s and [2]'s are all `FUTURECAR 41`s;
            // AmiGTA1, from the original's routine). He does not ride off:
            // taking it is a carjacking.
            Op::ParkedOn | Op::CarOn | Op::HellOn => {
                let what = match op {
                    Op::CarOn => "CAR_ON",
                    Op::HellOn => "HELL_ON",
                    _ => "PARKED_ON",
                };
                let d = self.decl_index(p1);
                let decl = &self.decls[d];
                let model = match decl.kind {
                    Some(DeclKind::Futurecar) => decl.handle,
                    Some(DeclKind::Car) if decl.handle == -1 => {
                        decl.nums.first().copied().unwrap_or(0)
                    }
                    _ => {
                        return Step::Wait(
                            "PARKED_ON, CAR_ON or HELL_ON of a declaration that is not a FUTURECAR: the original reads its numbers as one",
                        );
                    }
                };
                let model = if op == Op::HellOn { HELL_MODEL } else { model };
                let Some(car) = self.make_car(d, model, w) else {
                    self.log.push(format!(
                        "mission: {what} {p1} made no car of model {model}: the original stops here"
                    ));
                    return self.failure(slot);
                };
                if op != Op::ParkedOn {
                    w.car_driver_in(car);
                    self.log
                        .push(format!("mission: car {p1} parked, its driver in it"));
                } else {
                    self.log.push(format!("mission: car {p1} parked"));
                }
                self.paid(slot, w)
            }
            Op::FreezeTimed => {
                self.freeze_timer = p1;
                self.paid(slot, w)
            }
            // START_MODEL dummy _ _ _ cars: once he drives, he is put in a
            // model car made where his car stands, which waits for him
            // (`docs/MISSION_VM.md`, "The model car"). p5 is how many model
            // cars the job has, spent one at a time, here and by DO_MODEL;
            // with none left it takes p3. It waits while he is not driving.
            // Takes p2, never pays. p1 names a DUMMY on his car's block in
            // every stock use, which the car does not need.
            Op::StartModel => {
                if p5 <= 0 {
                    return self.failure(slot);
                }
                if !w.model_start() {
                    return Step::Stay;
                }
                let cmd = self.procs[slot].cmd;
                self.cmds[cmd].p[4] -= 1;
                self.log.push(format!(
                    "mission: model car out, {} left",
                    self.cmds[cmd].p[4]
                ));
                self.success(slot)
            }
            // DO_MODEL start target_won got_out target _: watches the
            // session START_MODEL p1 began (AmiGTA1's `GTA_CMD_DO_MODEL`).
            // Him dead or busted ends the session and the process. The car
            // p4 names written off or gone: p2, some 100 frames later. He
            // got out of the model car: p3. It went off: another, while
            // START_MODEL has any left, else p3. Never pays.
            Op::DoModel => {
                if w.player_arrested() || w.player_health() <= 0 {
                    w.model_return();
                    self.log
                        .push("mission: model car session ends with him".into());
                    return self.advance(slot, -1);
                }
                if p4 >= 0
                    && let Some(i) = self.bound_car(self.decl_index(p4))
                    && w.car_health(self.cars[i]) <= 0
                {
                    let p = &mut self.procs[slot];
                    p.state = p.state.saturating_add(1);
                    if p.state > MODEL_TARGET_WAIT {
                        self.log
                            .push(format!("mission: model car target {p4} wrecked"));
                        return self.success(slot);
                    }
                    return Step::Stay;
                }
                match w.model_state() {
                    Some(ModelState::Cancel) => self.failure(slot),
                    Some(ModelState::Dead) => {
                        let start = self.cmd_index(p1);
                        let left = self
                            .cmds
                            .get(start)
                            .filter(|c| c.op == Some(Op::StartModel));
                        if left.is_some_and(|c| c.p[4] > 0) && w.model_start() {
                            self.cmds[start].p[4] -= 1;
                            self.log.push(format!(
                                "mission: another model car, {} left",
                                self.cmds[start].p[4]
                            ));
                            return Step::Stay;
                        }
                        self.failure(slot)
                    }
                    _ => Step::Stay,
                }
            }
            // RETURN_CONTROL start: he has his own car back, wherever the
            // session is, and it is over; with none running it does nothing.
            // Every stock use follows the job's end, its failure or the
            // frenzy's. Pays p5 and takes p2 (DOSBox-X).
            Op::ReturnControl => {
                w.model_return();
                self.log.push("mission: control returned".into());
                self.paid(slot, w)
            }
            // FREEZE_ENTER / UNFREEZE_ENTER: the Enter key does nothing
            // until unfrozen (AmiGTA1's `freeze_enter`). Every stock use
            // follows a STEAL, and holds him in a car the script has rigged
            // ([1]'s `3516 FREEZE_ENTER` before `3540 SETBOMB 297 0 0 6`);
            // the place he drives it to unfreezes him ([103]'s `2301`), or
            // the job's failure does (`2461`). Pays p5, takes p2.
            Op::FreezeEnter | Op::UnfreezeEnter => {
                let frozen = op == Op::FreezeEnter;
                w.freeze_enter(frozen);
                let what = if frozen { "frozen" } else { "unfrozen" };
                self.log.push(format!("mission: Enter {what}"));
                self.paid(slot, w)
            }
            Op::BankAlarmOn => {
                if let Some([x, y, z]) = self.target_pixels(p4, w) {
                    let d = self.decl_index(p4);
                    let free = self.bank_alarms.iter().position(Option::is_none);
                    self.decls[d].second = free.map_or(-1, |i| i as i32);
                    if let Some(i) = free {
                        self.bank_alarms[i] = Some([x + 32, y + 32, z]);
                        self.log.push(format!("mission: bank alarm at {p4}"));
                    }
                }
                self.success(slot)
            }
            // BANK_ROBBERY: the heat and four heads; pays p5, takes p2.
            // Its car (p1) and alarm (p4) change nothing ported.
            Op::BankRobbery => {
                w.bank_robbery();
                self.log.push("mission: bank robbery".into());
                self.paid(slot, w)
            }
            // LOCK_DOOR / UNLOCK_DOOR: p1's car locked or unlocked, so the
            // player's Enter beside it does nothing until it is unlocked.
            // Stock uses name a FUTURECAR just made; an unmade one, or a
            // name that is no car, changes nothing (a guess). Pays p5,
            // takes p2.
            Op::LockDoor | Op::UnlockDoor => {
                let lock = op == Op::LockDoor;
                if let Some(i) = self.bound_car(self.decl_index(p1)) {
                    w.car_lock(self.cars[i], lock);
                }
                let what = if lock { "locked" } else { "unlocked" };
                self.log.push(format!("mission: car {p1} {what}"));
                self.paid(slot, w)
            }
            // SET_NO_COLLIDE / SET_COLLIDE: p1's car takes no damage, or
            // takes it again. It is "cannot be damaged", not "no collision"
            // (AmiGTA1's `car_invuln`, the original's `car+0x11f = 99`): a
            // ram, a bullet or a fire does it no harm, but a burst,
            // `EXPLODE_CAR` or a blast still wrecks it. [202]'s `4320
            // PARKED_ON 1200` / `4322 LOCK_DOOR 1200` / `4330 SET_NO_COLLIDE
            // 1200`; most other stock uses follow a `DESTROY` of the same car.
            // An unmade car, or a name that is no car, changes nothing. Pays
            // p5, takes p2.
            Op::SetNoCollide | Op::SetCollide => {
                let on = op == Op::SetNoCollide;
                if let Some(i) = self.bound_car(self.decl_index(p1)) {
                    w.car_invuln(self.cars[i], on);
                }
                let what = if on {
                    "cannot be damaged"
                } else {
                    "can be damaged again"
                };
                self.log.push(format!("mission: car {p1} {what}"));
                self.paid(slot, w)
            }
            // HUNTON car next mode target pay / HUNTOFF car next: p1's car
            // chases the player in mode p3 (1; 3 is the kamikaze, and 0 or
            // less counts as 1), or stops and drives on as traffic. p4 names
            // the target, the PLAYER in every stock use, and is not read.
            // [202]'s `3925 PARKED_ON 350` / `3926 DUMMYON 350` / `3927
            // HUNTON 350 0 1 209` ... `3934 HUNTOFF 350`. AmiGTA1's
            // `GTA_CMD_HUNTON`, unprobed. An unmade car, or a name that is no
            // car, changes nothing. Pays p5, takes p2.
            Op::Hunton | Op::Huntoff => {
                let mode = if op == Op::Huntoff { 0 } else { p[2].max(1) };
                if let Some(i) = self.bound_car(self.decl_index(p1)) {
                    w.car_hunt(self.cars[i], mode);
                    let what = match mode {
                        0 => "stops hunting",
                        HUNT_KAMIKAZE => "hunts the player, kamikaze",
                        _ => "hunts the player",
                    };
                    self.log.push(format!("mission: car {p1} {what}"));
                }
                self.paid(slot, w)
            }
            // MODEL_HUNT first next _ count _: the FUTURECARs labelled p1
            // up to p1 + p4 - 1 are made as model cars with drivers in
            // them, each with a bomb that goes off when he gets in, and
            // hunt him as kamikazes. With p2 not -1 the script carries on
            // in a child at the next line ([202]'s `1540 MODEL_HUNT 246 0 0
            // 2` → `1549 MOBILE_BRIEF`). This process stays here for good,
            // turning off the hunt of each that is wrecked. A declaration
            // already made, or not a FUTURECAR, is passed over. AmiGTA1's
            // `GTA_CMD_MODEL_HUNT`, unprobed. Never pays.
            Op::ModelHunt => {
                let count = p4.clamp(0, HUNT_WATCHED);
                if self.procs[slot].state == 1 {
                    for k in 0..count {
                        let Some(&d) = self.decl_labels.get(&(p1 + k)) else {
                            continue;
                        };
                        if self.decls[d].kind != Some(DeclKind::Futurecar) {
                            continue;
                        }
                        let Some(car) = self.make_car(d, HUNT_MODEL, w) else {
                            self.log
                                .push(format!("mission: MODEL_HUNT {} made no car", p1 + k));
                            continue;
                        };
                        w.car_driver_in(car);
                        w.car_setbomb(car, HUNT_BOMB);
                        w.car_hunt(car, HUNT_KAMIKAZE);
                        self.log.push(format!(
                            "mission: car {} hunts the player, kamikaze",
                            p1 + k
                        ));
                    }
                    if p[1] != -1 {
                        self.start_kick_child(slot, 0);
                    }
                    self.procs[slot].state = 2;
                    return Step::Stay;
                }
                for k in 0..count {
                    let bit = 1u16 << (k + 2);
                    if self.procs[slot].state & bit != 0 {
                        continue;
                    }
                    let Some(&d) = self.decl_labels.get(&(p1 + k)) else {
                        continue;
                    };
                    if let Some(i) = self.bound_car(d)
                        && w.car_health(self.cars[i]) <= 0
                    {
                        w.car_hunt(self.cars[i], 0);
                        self.procs[slot].state |= bit;
                        self.log.push(format!("mission: hunter {} wrecked", p1 + k));
                    }
                }
                Step::Stay
            }
            // DUMMYON: p1's car gets a driver and drives off as traffic,
            // dropping any SENDTO destination (AmiGTA1's
            // `gta_traffic_wake`; not probed). [202]'s `4820 DUMMYON 1272`
            // is how `4830 GET_DRIVER_INFO 1272` finds a driver. An unmade
            // car, or a name that is no car, changes nothing. Pays p5,
            // takes p2.
            Op::Dummyon => {
                if let Some(i) = self.bound_car(self.decl_index(p1)) {
                    w.car_dummy_on(self.cars[i]);
                    self.log.push(format!("mission: car {p1} driving"));
                }
                self.paid(slot, w)
            }
            Op::DummyDriveOn => {
                let car = self
                    .decl_labels
                    .get(&p1)
                    .and_then(|&index| self.bound_car(index))
                    .map(|i| self.cars[i]);
                let Some(car) = car.filter(|c| self.boarded_cars.contains(c)) else {
                    return Step::Stay;
                };
                w.car_dummy_on(car);
                self.paid(slot, w)
            }
            // SENDTO car _ _ place: p1's car drives itself by road to the
            // block of p4's place (a DUM_MISSION_TRIG's, in nearly every
            // stock use), stops there and stays, its driver in it
            // (DOSBox-X, docs/M6B_PROBES.md, SENDTO). The arrival is the
            // DUM_MISSION_TRIG's business, not this command's. p1 is the
            // car: [103]'s `365 SENDTO 235 0 0 225`, whose p1 is the
            // trigger, sends nothing, in the original too. Nor does a
            // place whose trigger is disabled: every stock script ENABLEs
            // its DUM_MISSION_TRIG just before it sends the car there. An
            // unmade car changes nothing. Pays p5 (0 in every stock use),
            // takes p2.
            Op::Sendto => {
                if let Some(i) = self.bound_car(self.decl_index(p1))
                    && !self.place_disabled(p4)
                    && let Some([x, y, _]) = self.target_pixels(p4, w)
                {
                    let (bx, by) = (x.div_euclid(64), y.div_euclid(64));
                    w.car_sendto(self.cars[i], bx, by);
                    self.log
                        .push(format!("mission: car {p1} sent to {p4} at ({bx},{by})"));
                }
                self.paid(slot, w)
            }
            // EXPLODE_CAR: p1's car blows up as any wrecked car does
            // (docs/MISSION_VM.md); a burnt-out wreck takes no more harm.
            // An unmade car, or a name that is no car, changes nothing.
            // Pays p5, takes p2.
            Op::ExplodeCar => {
                if let Some(i) = self.bound_car(self.decl_index(p1)) {
                    w.car_explode(self.cars[i]);
                }
                self.log.push(format!("mission: car {p1} exploded"));
                self.paid(slot, w)
            }
            // EXPL_LAST: the player's last car blows up as EXPLODE_CAR's
            // does: the one he sits in, else the one he last got out of,
            // else his starting car (GET_CAR_INFO's car for the PLAYER;
            // docs/M6B_PROBES.md, EXPL_LAST). Pays p5, takes p2.
            Op::ExplLast => {
                if let Some(car) = self.last_player_car {
                    w.car_explode(car);
                    self.log
                        .push(format!("mission: his last car {car} exploded"));
                }
                self.paid(slot, w)
            }
            // EXPL_PED can target a body until its pool record is reclaimed.
            Op::ExplPed => {
                if let Some(&index) = self.decl_labels.get(&p1) {
                    let d = &self.decls[index];
                    match d.kind {
                        Some(DeclKind::Player) => {
                            if let Some(car) = w.occupied_car() {
                                self.expl_ped_cars.insert(car);
                            } else if w.player_on_foot() && w.player_health() > 0 {
                                w.ped_explode(None);
                            }
                        }
                        Some(DeclKind::Ped) => {
                            if let Some(car) = self.occupied_seat(d.label, w) {
                                self.expl_ped_cars.insert(car);
                            } else if let Some(&serial) = self.ped_serials.get(&d.label) {
                                w.ped_explode(Some(serial));
                            }
                        }
                        _ => {}
                    }
                }
                self.paid(slot, w)
            }
            // SETBOMB car _ _ kind: a bomb of kind p4 in p1's car, or none
            // for kind 0 (AmiGTA1's `script_setbomb`). The stock kinds: 1
            // armed by his fire ([102]'s `5581 SETBOMB 213 0 0 1`), 2 a
            // five-second fuse (the booby-trapped cars of [202]'s
            // `2902 SETBOMB 295 -1 -1 2`), 4 off once its damage is above
            // 10, 6 off when he slows down. An unmade car, or a name that
            // is no car, changes nothing. Pays p5 (a disarm's reward, as
            // `3570 SETBOMB 297 0 0 0 20000`), takes p2.
            Op::Setbomb => {
                if let Some(i) = self.bound_car(self.decl_index(p1)) {
                    w.car_setbomb(self.cars[i], p4);
                    self.log.push(format!("mission: car {p1} bomb {p4}"));
                }
                self.paid(slot, w)
            }
            // ARMEDMESS / DISARMMESS: the `bomb_on` or `bomb_off` text,
            // shown on the big card as AmiGTA1 does. Pays p5, takes p2.
            Op::Armedmess | Op::Disarmmess => {
                let armed = op == Op::Armedmess;
                w.bomb_message(armed);
                let key = if armed { "bomb_on" } else { "bomb_off" };
                self.log.push(format!("mission: message {key}"));
                self.paid(slot, w)
            }
            // EXPLODE / PLAIN_EXPL_BUILDING / EXPL_NO_FIRE: a blast on face
            // p4 (0 W, 1 E, 2 N, 3 S) of the block p1's declaration (a DUMMY
            // or a TARGET) stands on, with two fires; EXPLODE also leaves
            // rubble. AmiGTA1 (`gta_script_run.c`, `script_explode`); the
            // three are otherwise alike there, unmeasured. A name that is no
            // declaration does nothing. Pays p5, takes p2.
            Op::Explode | Op::PlainExplBuilding | Op::ExplNoFire => {
                if let Some(d) = self.decl_labels.get(&p1).and_then(|&i| self.decls.get(i)) {
                    let [x, y, _] = d.pos;
                    let face = p4 & 3;
                    w.explode_block(x, y, face, op == Op::Explode);
                    self.log
                        .push(format!("mission: block ({x},{y}) face {face} exploded"));
                }
                self.paid(slot, w)
            }
            // CHANGE_BLOCK / CHANGE_TYPE: p1 is a BLOCK_INFO `(x,y,z) a b`.
            // CHANGE_BLOCK makes `a` the block's type word (bits 16 to 23 its
            // extra byte), CHANGE_TYPE makes face `a` (0 W, 1 E, 2 N, 3 S,
            // 4 lid) tile `b`; as measured in the DOS original
            // (`change_block.probe`). A name that is no BLOCK_INFO changes
            // nothing (a guess). Pays p5, takes p2.
            Op::ChangeBlock | Op::ChangeType => {
                if let Some(d) = self
                    .decls
                    .get(self.decl_index(p1))
                    .filter(|d| d.kind == Some(DeclKind::BlockInfo))
                {
                    let [x, y, z] = d.pos;
                    let layer = crate::map::LAYERS - 1 - z;
                    let a = d.nums.first().copied().unwrap_or(0);
                    let b = d.nums.get(1).copied().unwrap_or(0);
                    if op == Op::ChangeBlock {
                        w.map_type(x, y, layer, a as u32);
                        self.log
                            .push(format!("mission: block ({x},{y},{z}) type {a:#x}"));
                    } else {
                        w.map_face(x, y, layer, a as u8, b as u8);
                        self.log
                            .push(format!("mission: block ({x},{y},{z}) face {a} tile {b}"));
                    }
                }
                self.paid(slot, w)
            }
            Op::BankAlarmOff => {
                if let Some(d) = self.decls.get(self.decl_index(p1))
                    && let Some(source) = self.bank_alarms.get_mut(d.second as usize)
                {
                    *source = None;
                }
                self.paid(slot, w)
            }
            Op::PedOn => {
                let index = self.decl_index(p1);
                let Some(d) = self.decls.get_mut(index) else {
                    return self.failure(slot);
                };
                if !matches!(d.kind, Some(DeclKind::Futureped | DeclKind::Ped)) {
                    return Step::Wait("PED_ON needs a pedestrian declaration");
                }
                let turn = d.nums.get(1).copied().unwrap_or(0);
                let Some((ped, serial)) = w.ped_on(d.pos, turn, p4) else {
                    self.log
                        .push(format!("mission: PED_ON {p1} found no room for him"));
                    return self.failure(slot);
                };
                d.kind = Some(DeclKind::Ped);
                d.handle = ped as i32;
                self.seated_drivers.remove(&d.label);
                self.passengers.remove(&d.label);
                self.boarding.remove(&d.label);
                self.ped_serials.insert(d.label, serial);
                if d.flag == 0 {
                    self.temporary_peds.push(serial);
                }
                // He takes the declaration's first number as his type, after
                // the goal p5 names, as CHANGE_PED_TYPE gives one
                // (`ped_on_types.probe`; docs/M6B_PROBES.md, PED_ON types).
                let ty = d.nums.first().copied().unwrap_or(0);
                let goal = self.ped_goal(ty, p5, w);
                w.ped_type(serial, ty, goal);
                self.log.push(format!("mission: pedestrian {p1} spawned"));
                self.success(slot)
            }
            Op::GetCarInfo => {
                let Some(&dest) = self.decl_labels.get(&p4) else {
                    return self.failure(slot);
                };
                let kind = self.decl_labels.get(&p1).and_then(|&i| self.decls[i].kind);
                let car = match kind {
                    Some(DeclKind::Player) => self.last_player_car,
                    Some(DeclKind::Ped) => self
                        .passengers
                        .get(&p1)
                        .copied()
                        .filter(|&car| w.car_model(car).is_some())
                        .or_else(|| {
                            self.seated_drivers
                                .get(&p1)
                                .copied()
                                .filter(|&car| w.driver_model(car).is_some())
                        }),
                    _ => None,
                };
                let Some(car) = car else {
                    return self.failure(slot);
                };
                let handle = self
                    .cars
                    .iter()
                    .position(|&serial| serial == car)
                    .unwrap_or_else(|| {
                        self.cars.push(car);
                        self.cars.len() - 1
                    });
                let previous = self.bound_car(dest);
                if previous != Some(handle) {
                    // Release a temporary car we owned before its only owner
                    // label is overwritten. Borrowed vehicles keep their owner.
                    if self.car_aliases.insert(dest)
                        && self.decls[dest].flag == 0
                        && let Some(previous) = previous
                    {
                        w.car_unmark(self.cars[previous]);
                    }
                }
                self.decls[dest].kind = Some(DeclKind::Car);
                self.decls[dest].handle = handle as i32;
                self.ped_serials.remove(&p4);
                self.seated_drivers.remove(&p4);
                self.passengers.remove(&p4);
                self.boarding.remove(&p4);
                self.paid(slot, w)
            }
            Op::GetDriverInfo => {
                let Some(car) = self
                    .decl_labels
                    .get(&p1)
                    .and_then(|&i| self.bound_car(i))
                    .map(|i| self.cars[i])
                else {
                    return self.failure(slot);
                };
                let Some(&dest) = self.decl_labels.get(&p4) else {
                    return self.failure(slot);
                };
                if w.driver_model(car).is_none() {
                    return self.failure(slot);
                }
                let d = &mut self.decls[dest];
                d.kind = Some(DeclKind::Ped);
                d.handle = -1; // A seated driver has no pedestrian pool slot.
                self.ped_serials.remove(&p4);
                self.passengers.remove(&p4);
                self.boarding.remove(&p4);
                self.seated_drivers.insert(p4, car);
                self.paid(slot, w)
            }
            Op::PedOutOfCar => {
                let Some(&index) = self.decl_labels.get(&p1) else {
                    return Step::Stay;
                };
                let seated = self.seated_drivers.get(&p1).copied();
                let Some(car) = seated.or_else(|| self.bound_car(index).map(|i| self.cars[i]))
                else {
                    return if self.decls[index].kind == Some(DeclKind::Ped)
                        && self.decls[index].handle >= 0
                    {
                        self.paid(slot, w)
                    } else {
                        Step::Stay
                    };
                };
                match w.driver_out(car) {
                    DriverExit::NoPedSlot => Step::Stay,
                    DriverExit::NoDriver if seated.is_some() => self.paid(slot, w),
                    DriverExit::NoDriver => self.failure(slot),
                    DriverExit::OnFoot { slot: ped, serial } => {
                        self.boarded_cars.remove(&car);
                        if self.seated_police.remove(&car) {
                            w.ped_police(serial);
                        }
                        let mut permanent = false;
                        self.seated_drivers.retain(|label, vehicle| {
                            if *vehicle != car {
                                return true;
                            }
                            let d = &mut self.decls[self.decl_labels[label]];
                            d.handle = ped as i32;
                            permanent |= d.flag != 0;
                            self.ped_serials.insert(*label, serial);
                            false
                        });
                        if !permanent {
                            self.temporary_peds.push(serial);
                        }
                        if let Some(arrow) = &mut self.arrow
                            && arrow.follows == Follows::Driver(car)
                        {
                            arrow.follows = Follows::Ped(ped);
                        }
                        self.paid(slot, w)
                    }
                }
            }
            Op::RemapPed => {
                if p4 >= 0
                    && let Some(&serial) = self.ped_serials.get(&p1)
                {
                    w.ped_remap(serial, p4);
                }
                self.paid(slot, w)
            }
            // REMAP_CAR: p1's car takes paint p4, as a SPRAY shop's (London's
            // executable; the base game pays and branches but leaves the paint;
            // docs/M6B_PROBES.md). An unmade car changes nothing. Pays p5,
            // takes p2.
            Op::RemapCar => {
                if let Some(i) = self.bound_car(self.decl_index(p1)) {
                    w.car_remap(self.cars[i], p4);
                }
                self.log.push(format!("mission: car {p1} repainted {p4}"));
                self.paid(slot, w)
            }
            // The pedestrian takes type p4 after p5 (docs/MISSION_VM.md).
            // One not made, or a driver still in his seat, is left as he
            // is. Takes p2, unpaid, as AmiGTA1's does.
            Op::ChangePedType => {
                let label = self.decls.get(self.decl_index(p1)).map(|d| d.label);
                if let Some(&serial) = label.and_then(|l| self.ped_serials.get(&l)) {
                    let goal = self.ped_goal(p4, p5, w);
                    w.ped_type(serial, p4, goal);
                }
                self.log
                    .push(format!("mission: pedestrian {p1} becomes type {p4}"));
                self.success(slot)
            }
            // PED_BACK car _ _ ped: p4's pedestrian walks to p1's car and
            // gets in by its back door (step_boarding); the scripts wait for
            // that with IS_PED_IN_CAR. It takes p2 at once, as the DOS original's
            // did (`ped_back.probe`); p3 when either is not there to do it,
            // and a car with no back door is the original's fatal error.
            Op::PedBack => {
                let label = self.decls.get(self.decl_index(p4)).map(|d| d.label);
                if label.is_some_and(|l| self.passengers.contains_key(&l)) {
                    return self.paid(slot, w);
                }
                let car = self.bound_car(self.decl_index(p1)).map(|i| self.cars[i]);
                let serial = label.and_then(|l| self.ped_serials.get(&l).copied());
                let (Some(car), Some(label), Some(serial)) = (car, label, serial) else {
                    return self.failure(slot);
                };
                if w.ped_dead(serial) || w.car_health(car) == 0 {
                    return self.failure(slot);
                }
                if !w.car_back_door(car) {
                    return Step::Wait(
                        "PED_BACK into a car with no back door: the original stops here (error 224.254)",
                    );
                }
                self.boarding.insert(label, (p1, car));
                self.log
                    .push(format!("mission: pedestrian {p4} goes to car {p1}"));
                self.paid(slot, w)
            }
            // ARROWPED reads the raw slot even before PED_ON. A handle of
            // -1 leaves the existing marker alone. Both setters restart the
            // easing, pay p5 and take p2.
            Op::Arrowcar | Op::Arrowped => {
                let index = self.decl_index(p1);
                let follows = if op == Op::Arrowped {
                    self.decls.get(index).and_then(|d| {
                        if let Some(car) = self.seat_of(d.label) {
                            return Some(Follows::Driver(car));
                        }
                        let handle = if d.kind == Some(DeclKind::Dummy) {
                            d.nums.get(1).copied().unwrap_or(0)
                        } else {
                            d.handle
                        };
                        let slot = handle as u16;
                        (slot != u16::MAX).then_some(Follows::Ped(usize::from(slot)))
                    })
                } else {
                    self.bound_car(index).map(Follows::Car)
                };
                if let Some(follows) = follows {
                    let (target, at, from) = self
                        .arrow
                        .map_or(([0; 3], None, (0, 0)), |a| (a.target, a.at, a.from));
                    self.arrow = Some(Arrow {
                        follows,
                        target,
                        ease: 0,
                        at,
                        from,
                    });
                    let kind = if op == Op::Arrowped {
                        "pedestrian"
                    } else {
                        "car"
                    };
                    self.log.push(format!("mission: arrow at {kind} {p1}"));
                }
                self.paid(slot, w)
            }
            // Is p1's ped in a car (its +0x66 6 or 7), and with p4
            // above -1, a car of model p4? Then pay and take p2; otherwise,
            // or with a handle of -1, take p3. GTA's scripts name the PLAYER
            // in all but 24 uses, which name `FUTUREPED`s (and once a
            // `DUMMY`).
            Op::IsPedInCar => {
                let target = self.decls.get(self.decl_index(p1));
                let model = match target.and_then(|d| d.kind) {
                    Some(DeclKind::Player) => w.player_in_car(),
                    Some(DeclKind::Ped) => match self.passengers.get(&p1) {
                        Some(&car) => w.car_model(car),
                        None => self
                            .seated_drivers
                            .get(&p1)
                            .and_then(|&car| w.driver_model(car)),
                    },
                    _ => None,
                };
                match model {
                    Some(model) if p4 < 0 || i32::from(model) == p4 => self.paid(slot, w),
                    _ => self.failure(slot),
                }
            }
            // Is the root player in p1's car (his state 0, his car
            // the handle), and with p4 above -1, is its colour (+0x23b) p4?
            // Then pay and take p2; otherwise, or with a handle of -1, p3.
            Op::CheckCar => {
                let target = self.bound_car(self.decl_index(p1));
                // CHECK_CAR uses SPRAY numbers: 0 is the base paint, then
                // 1 and up for the zero-based remap indices used by gates.
                if target.is_some_and(|i| w.player_car() == Some(self.cars[i]))
                    && (p4 < 0 || w.player_car_colour().map_or(0, |index| index + 1) == p4)
                {
                    self.paid(slot, w)
                } else {
                    self.failure(slot)
                }
            }
            Op::DeadArrested => {
                let target = self.decls.get(self.decl_index(p1));
                if target.is_some_and(|d| d.kind == Some(DeclKind::Player))
                    && (w.player_arrested() || w.player_health() <= 0)
                {
                    self.success(slot)
                } else {
                    self.failure(slot)
                }
            }
            // DEAD_ARRESTED without the death test, as in AmiGTA1
            // (https://github.com/angree/AmiGTA1): the named player under the
            // Busted card takes p2, anything else p3. Every use names the
            // PLAYER and loops on its own label; p4 is unused and it does
            // not pay.
            Op::IsPedArrested => {
                let target = self.decls.get(self.decl_index(p1));
                if target.is_some_and(|d| d.kind == Some(DeclKind::Player)) && w.player_arrested() {
                    self.success(slot)
                } else {
                    self.failure(slot)
                }
            }
            // Is the made pedestrian p1 lying on the ground alive (punched
            // down, mostly)? Then pay and take p2; otherwise, or for the
            // player, one not made, seated or dead, p3, which every use
            // points back at its own line to wait. p4 is unused. AmiGTA1's
            // (https://github.com/angree/AmiGTA1, `native/gta_script_run.c`).
            Op::IsPedStunned => match self.ped_on_foot(p1, w) {
                Some(serial) if w.ped_stunned(serial) => self.paid(slot, w),
                _ => self.failure(slot),
            },
            // Is p1 dead (no health left)? Then pay and take p2, otherwise
            // p3. A made ped (kind 99) with p4 above 0 must also have been
            // killed by p4 (its +0x54).
            Op::IsGoalDead => {
                if self.destroyed(p1, w) && (p4 <= 0 || self.killed_by(p1, p4, w)) {
                    self.paid(slot, w)
                } else {
                    self.failure(slot)
                }
            }
            Op::Locate => {
                self.arm_timeout(slot, p4);
                let radius = if p5 == 0 { 16 } else { p5.max(0) as u32 };
                let (x, y, _) = w.player_pos();
                // 16.16 world coordinates to the mission's 64 pixels per block.
                let (px, py) = (x >> 15, y >> 15);
                if w.player_on_foot()
                    && self.target_pixels(p1, w).is_some_and(|[tx, ty, _]| {
                        tx.abs_diff(px) < radius && ty.abs_diff(py) < radius
                    })
                {
                    self.success(slot)
                } else if self.timeout_over(slot) {
                    self.failure(slot)
                } else {
                    Step::Stay
                }
            }
            // AmiGTA1's GOTO checks the target's current X/Y block. Reaching
            // it on the last frame still succeeds.
            Op::Goto => {
                self.arm_timeout(slot, p4);
                let (x, y, _) = w.player_pos(); // 16.16, 32 world pixels per block
                if self
                    .target_pixels(p1, w)
                    .is_some_and(|[tx, ty, _]| (x >> 21, y >> 21) == (tx >> 6, ty >> 6))
                {
                    self.paid(slot, w)
                } else if self.timeout_over(slot) {
                    self.failure(slot)
                } else {
                    Step::Stay
                }
            }
            // Arriving, the state becomes p4 + 5 (0 when p4 is not
            // above 0). Once he is at the wheel of p1's car, it
            // plays sound 17, pays and takes p2. Until then, with p4
            // above 0 it takes p3 p4 frames after arriving; with none it
            // waits for good.
            Op::Steal => {
                self.arm_timeout(slot, p4);
                let car = self.bound_car(self.decl_index(p1));
                if car.is_some_and(|i| w.player_car() == Some(self.cars[i]))
                    && w.player_health() > 0
                {
                    w.steal_sound();
                    self.log.push(format!("mission: he has car {p1}"));
                    return self.paid(slot, w);
                }
                if self.timeout_over(slot) {
                    return self.failure(slot);
                }
                Step::Stay
            }
            // Arriving, the state becomes p4 + 5 (0 when p4 is not above
            // 0). Once p1 is dead or destroyed it pays and takes p2, even
            // on the expiry frame. Until then, with p4 above 0 it takes p3
            // p4 frames after arriving; with none it waits for good, so the
            // stock scripts' p3 of 0 or -1 is never taken.
            Op::Destroy => {
                self.arm_timeout(slot, p4);
                if self.destroyed(p1, w) {
                    self.log.push(format!("mission: {p1} destroyed"));
                    return self.paid(slot, w);
                }
                if self.timeout_over(slot) {
                    return self.failure(slot);
                }
                Step::Stay
            }
            // p1's pedestrian is taken out of the world: no body, no score,
            // no heat, as when he walks indoors at the end of a WAIT_FOR_PED.
            // His serial stays bound, so IS_GOAL_DEAD and DESTROY count him
            // gone; the stock scripts stop their death watchers first. An
            // arrow on him goes out. Anyone unmade, seated or already dead is
            // left alone. Pays p5 and takes p2.
            Op::KillPed => {
                let index = self.decl_index(p1);
                if let Some(d) = self.decls.get(index)
                    && d.kind == Some(DeclKind::Ped)
                    && self.seat_of(d.label).is_none()
                    && let Some(&serial) = self.ped_serials.get(&d.label)
                    && !w.ped_dead(serial)
                {
                    let label = d.label;
                    w.ped_remove(serial);
                    self.log
                        .push(format!("mission: pedestrian {p1} taken away"));
                    if let Ok(ped) = usize::try_from(self.decls[index].handle)
                        && self.arrow.is_some_and(|a| a.follows == Follows::Ped(ped))
                    {
                        self.arrow = None;
                    }
                    self.decls[index].handle = -1;
                    self.boarding.remove(&label);
                    self.temporary_peds.retain(|&s| s != serial);
                }
                self.paid(slot, w)
            }
            // PED_SENDTO where _ _ who: p4's pedestrian walks to p1's place
            // (a TARGET mostly; a block declaration's centre) and stands
            // there. An order, not a wait: it takes p2 at once, unpaid, as
            // AmiGTA1's does; p3 when he is not made, is seated or is dead.
            // A PED_BACK walk he was on is given up.
            Op::PedSendto => {
                let (Some(serial), Some(at)) = (self.ped_on_foot(p4, w), self.walk_point(p1, w))
                else {
                    return self.failure(slot);
                };
                let label = self.decls[self.decl_index(p4)].label;
                self.boarding.remove(&label);
                w.ped_sendto(serial, at, 0);
                self.log
                    .push(format!("mission: pedestrian {p4} walks to {p1}"));
                self.success(slot)
            }
            // WAIT_FOR_PED where _ _ who: waits until p4's pedestrian is
            // within half a block of p1's place, then pays p5 and takes p2.
            // p3 once he is dead or gone (or never made): the stock
            // scripts point it at -1 to end a patrol loop whose walker was
            // killed, at the next walker's line, or back at the wait itself.
            Op::WaitForPed => {
                let Some(serial) = self.ped_on_foot(p4, w) else {
                    return self.failure(slot);
                };
                match self.walk_point(p1, w) {
                    Some(at) if w.ped_at(serial, at) => {
                        self.log
                            .push(format!("mission: pedestrian {p4} is at {p1}"));
                        self.paid(slot, w)
                    }
                    _ => Step::Stay,
                }
            }
            // SET_PED_SPEED who _ _ pace: the pace p1's pedestrian walks at
            // when sent (2 walks, 3 jogs, 4 runs), at once if he is walking
            // now. One not made is left alone. Pays p5, takes p2.
            Op::SetPedSpeed => {
                let label = self.decls.get(self.decl_index(p1)).map(|d| d.label);
                if let Some(&serial) = label.and_then(|l| self.ped_serials.get(&l)) {
                    w.ped_speed(serial, p4);
                }
                self.paid(slot, w)
            }
            // PED_WEAPON who _ _ gun: p1's pedestrian carries gun p4 from
            // now on, by the crates' numbering (1 pistol, 2 machine gun, 3
            // rocket, 4 flamethrower; `ped_weapon.probe`), whatever his
            // type; a gunman fires it. One not made, seated or dead is left
            // alone. Pays p5 and takes p2, as AmiGTA1's does: it never
            // takes p3 (the stock scripts give 0 or -1 there).
            Op::PedWeapon => {
                if let Some(serial) = self.ped_on_foot(p1, w) {
                    w.ped_weapon(serial, p4);
                    self.log
                        .push(format!("mission: pedestrian {p1} carries weapon {p4}"));
                }
                self.paid(slot, w)
            }
            // PED_POLICE who: dress p1's made pedestrian in the police uniform
            // without giving him the police brain (AmiGTA1's `ped_police`).
            // Also handles seated drivers bound via GET_DRIVER_INFO (`[103]`
            // 4840 & 5880) by applying the uniform when PED_OUT_OF_CAR exits
            // him. Pays p5 and takes p2 (never p3).
            Op::PedPolice => {
                if let Some(serial) = self.ped_on_foot(p1, w) {
                    w.ped_police(serial);
                    self.log
                        .push(format!("mission: pedestrian {p1} wears police uniform"));
                } else if let Some(&car) = self.seated_drivers.get(&p1)
                    && w.driver_model(car).is_some()
                {
                    self.seated_police.insert(car);
                    self.log
                        .push(format!("mission: driver {p1} wears police uniform"));
                }
                self.paid(slot, w)
            }
            // The arrow at p1's position (-1 puts it out), a block
            // corner nudged to its centre; then pay and move on. It
            // sets the target and starts the easing again from 0; the arrow
            // stands where it stood until the frame places it.
            Op::Arrow => {
                if p1 != -1
                    && let Some([x, y, z]) = self.walk_point(p1, w)
                {
                    let (at, from) = self.arrow.map_or((None, (0, 0)), |a| (a.at, a.from));
                    self.arrow = Some(Arrow {
                        follows: Follows::Point,
                        target: [x << 16, y << 16, z << 16],
                        ease: 0,
                        at,
                        from,
                    });
                    self.log.push(format!("mission: arrow at {p1}"));
                } else {
                    self.arrow = None;
                }
                self.paid(slot, w)
            }
            // The arrow out; pay and move on.
            Op::ArrowOff => {
                self.arrow = None;
                self.paid(slot, w)
            }
            // A crate of the POWERUP's kind (+4) holding its amount
            // (+8) on its block. It moves on by p2 without pay,
            // whether a crate was made or not.
            Op::PowerupOn => {
                let made = self.decls.get(self.decl_index(p1)).is_some_and(|d| {
                    let block = original_pixels(d).map(|pixel| pixel >> 6);
                    w.powerup_on(block, d.handle, d.second)
                });
                if !made {
                    self.log
                        .push(format!("mission: POWERUP_ON {p1} made no crate"));
                }
                self.success(slot)
            }
            // The first crate or item on p1's block taken away,
            // opened or not; pay and move on whether there was one
            // or not.
            Op::PowerupOff => {
                let Some(d) = self.powerup(p1) else {
                    return Step::Wait("POWERUP_OFF of a declaration that is not a POWERUP");
                };
                let [bx, by, _] = self.decls[d].pos;
                w.powerup_off(bx, by);
                self.paid(slot, w)
            }
            // Arriving, the state becomes p4 + 5 (0 when p4 is not
            // above 0). Nothing left on p1's block (taken, or turned off): pay
            // and take p2. Still there: with p4 above 0 the state counts down,
            // and p3 is taken when it reaches 5, p4 frames after arriving
            // (that frame included); with none, p3 at once. A kind 15 also
            // plays sound 12 then (the voice's line 12).
            Op::IsPowerupDone => {
                let Some(d) = self.powerup(p1) else {
                    return Step::Wait("IS_POWERUP_DONE of a declaration that is not a POWERUP");
                };
                self.arm_timeout(slot, p4);
                let [bx, by, _] = self.decls[d].pos;
                if !w.powerup_there(bx, by) {
                    return self.paid(slot, w);
                }
                if p4 <= 0 || self.timeout_over(slot) {
                    if self.decls[d].handle == KIND_15_POWERUP {
                        w.say_voice(crate::audio::voice::BUSTED_WASTED);
                    }
                    return self.failure(slot);
                }
                Step::Stay
            }
            // p1's door turned on or off,
            // then pay and move on. While the door is opening or
            // closing it is refused and the process stays on the command.
            Op::DoorOn | Op::DoorOff => {
                let decl = if op == Op::DoorOn {
                    let Some(&decl) = self.decl_labels.get(&p1) else {
                        return self.failure(slot);
                    };
                    decl
                } else {
                    self.decl_index(p1)
                };
                let Some(door) = self.doors.iter_mut().find(|door| door.decl == decl) else {
                    // NYC [2] turns on two DUMMYs between its barriers.
                    if op == Op::DoorOn {
                        return self.paid(slot, w);
                    }
                    return Step::Wait("a door command with no door record");
                };
                if matches!(door.state, DoorState::Opening | DoorState::Closing) {
                    return Step::Stay;
                }
                door.on = op == Op::DoorOn;
                self.paid(slot, w)
            }
            Op::OpenDoor => {
                let Some(&decl) = self.decl_labels.get(&p1) else {
                    return Step::Wait("OPEN_DOOR names no declaration");
                };
                let handle = self.decls[decl].handle;
                if handle == -1 {
                    return self.failure(slot);
                }
                let k = handle as usize;
                if k >= MAX_DOORS {
                    return Step::Wait("OPEN_DOOR handle outside the door table");
                }
                // DOS also pays for an unused slot in its fixed door table.
                if k < self.doors.len() {
                    self.door_open(k, w);
                }
                self.paid(slot, w)
            }
            // p1's door starts to shut, whatever it was doing;
            // then pay and take p2. With no door (a handle of
            // -1) it takes p3.
            Op::CloseDoor => {
                let decl = self.decl_index(p1);
                let Some(k) = self.doors.iter().position(|door| door.decl == decl) else {
                    return self.failure(slot);
                };
                self.door_close(k, w);
                self.paid(slot, w)
            }
            Op::Crane => {
                let Some(d) = self
                    .decl_labels
                    .get(&p1)
                    .map(|&i| &self.decls[i])
                    .filter(|d| d.kind == Some(DeclKind::Crane))
                else {
                    return self.failure(slot);
                };
                let Some(bay) = self.decl_labels.get(&p4).map(|&i| self.decls[i].pos) else {
                    return self.failure(slot);
                };
                let Some(crane) = self.cranes.get_mut(d.handle as usize) else {
                    return self.failure(slot);
                };
                if self.procs[slot].state == 1 {
                    if !crane.offer(bay, w) {
                        return self.failure(slot);
                    }
                    self.procs[slot].state = 2;
                }
                match crane.result.take() {
                    Some(true) => self.paid(slot, w),
                    Some(false) => self.failure(slot),
                    None => Step::Stay,
                }
            }
            Op::DoGta => {
                let Some(d) = self
                    .decl_labels
                    .get(&p1)
                    .map(|&i| &self.decls[i])
                    .filter(|d| d.kind == Some(DeclKind::GtaDemand))
                else {
                    return self.failure(slot);
                };
                let [index, model, remap, need, ..] = d.nums[..] else {
                    return self.failure(slot);
                };
                let Some(crane) = self.cranes.get_mut(index as usize) else {
                    return self.failure(slot);
                };
                if self.procs[slot].state == 1 {
                    if need <= 0 {
                        return self.failure(slot);
                    }
                    crane.demand = Some(super::crane::Demand {
                        model,
                        remap,
                        remaining: need,
                    });
                    self.procs[slot].state = 2;
                }
                if crane.demand.is_some_and(|d| d.remaining == 0) {
                    crane.demand = None;
                    self.paid(slot, w)
                } else {
                    Step::Stay
                }
            }
            Op::Park => self.park(p, slot, w),
            // Text p5 (a word) by the talk icon (kind 4);
            // moves on by p2 without pay.
            Op::SpeechBrief => {
                let key = i32::from(p5 as i16);
                if key < FIRST_BRIEF_KEY {
                    return Step::Wait("SPEECH_BRIEF of a key below 1000: the original stops here");
                }
                self.briefs.push(Brief::Box {
                    icon: BriefKind::Talk,
                    key,
                });
                self.log.push(format!("mission: brief {key} (speech)"));
                self.success(slot)
            }
            // AmiGTA1's: text p5 on the pager, then on by p2 without pay.
            Op::PBrief => self.pager(p5, None, slot),
            // AmiGTA1's: text p5 on the pager with p4 seconds counting down
            // beside it, then on by p2 without pay.
            Op::PBriefTimed => self.pager(p5, Some(p4), slot),
            // AmiGTA1's: the pager is taken down, then pay and take p2. GTA's
            // scripts name the `P_BRIEF_TIMED` in p1 and give no p5.
            Op::CancelBriefing => {
                self.briefs.push(Brief::PagerOff);
                self.log.push("mission: the pager is taken down".into());
                self.paid(slot, w)
            }
            // AmiGTA1's: text p5 on the big card in the middle of the screen
            // (2500 MISSION COMPLETE!, 2501 MISSION FAILED!), then on by p2
            // without pay. Every key GTA's scripts give it is 1000 or more.
            Op::MessageBrief => {
                if p5 < FIRST_BRIEF_KEY {
                    return Step::Wait("MESSAGE_BRIEF of a key below 1000: not yet specified");
                }
                self.briefs.push(Brief::Big { key: p5 });
                self.log.push(format!("mission: message {p5}"));
                if let Some(&(_, line)) = SPOKEN_CARDS.iter().find(|&&(k, _)| k == p5) {
                    w.say_voice(line);
                }
                self.success(slot)
            }
            Op::Answer => self.answer_call(p, slot, ci, w),
            Op::Mphone => self.mphone(p, slot, ci, w),
            // The loop and clean-ups above, then pay and move on.
            Op::Reset | Op::ResetWithBriefs => {
                self.end_others(slot);
                self.clean_up(w);
                if op == Op::ResetWithBriefs {
                    self.briefs.push(Brief::Clear);
                }
                self.log.push(format!("mission: {}", op.name()));
                self.paid(slot, w)
            }
            // A kill frenzy's process: keep class 2, which `RESET` spares
            // and `RESET_KF` ends. Then pay and take p2.
            Op::KfProcess => {
                self.procs[slot].keep = 2;
                self.paid(slot, w)
            }
            // Every other frenzy process ends (re-arming its trigger), so a
            // lost frenzy's `FRENZY_CHECK` cannot pay later. Then pay and
            // take p2.
            Op::ResetKf => {
                let mut ended = 0;
                for s in FIRST_SCRIPT_SLOT..SLOTS {
                    if s != slot && self.procs[s].in_use && self.procs[s].keep == 2 {
                        self.kill(s);
                        ended += 1;
                    }
                }
                self.log
                    .push(format!("mission: RESET_KF ends {ended} frenzy process(es)"));
                self.paid(slot, w)
            }
            // The score as it stands goes into p4 of the command at p1,
            // that `FRENZY_CHECK`'s start. Then pay and take p2.
            Op::FrenzySet => {
                let now = w.score().clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                if let Some(&target) = self.cmd_labels.get(&p1) {
                    self.cmds[target].p[3] = now;
                }
                self.log
                    .push(format!("mission: FRENZY_SET {now} into line {p1}"));
                self.paid(slot, w)
            }
            // Points earned since p4 (`FRENZY_SET`'s score) short of p1:
            // take p3 (the stock scripts name itself). Otherwise the
            // frenzy is won: voice 4, then pay p5 and take p2.
            Op::FrenzyCheck => {
                if w.score() - i64::from(p4) < i64::from(p1) {
                    return self.failure(slot);
                }
                self.log.push(format!("mission: FRENZY_CHECK {p1} met"));
                w.say_voice(crate::audio::voice::FRENZY_PASSED);
                self.paid(slot, w)
            }
            // The endless weapon goes now and the weapons he had come
            // back. p1 names the crate. Then pay and take p2.
            Op::StopFrenzy => {
                w.stop_endless();
                self.paid(slot, w)
            }
            // Text p5 by the skull. p4 is the time limit in seconds; no
            // clock shows for it (DOSBox-X). On by p2 without pay.
            Op::FrenzyBrief => {
                let key = i32::from(p5 as i16);
                if key < FIRST_BRIEF_KEY {
                    return Step::Wait("FRENZY_BRIEF of a key below 1000: not yet specified");
                }
                self.briefs.push(Brief::Box {
                    icon: BriefKind::Skull,
                    key,
                });
                self.log.push(format!("mission: brief {key} (frenzy)"));
                self.success(slot)
            }
            // The frenzy's clocks, which decide nothing (the `SURVIVE`
            // beside them does): `KF_BRIEF_TIMED` sets clock 0 to p4
            // seconds and says "Kill frenzy!" (voice 3), `KF_BRIEF_GENERAL`
            // sets clock 1, and the cancels clear them. Their p5 (a row of
            // dots) is not shown. Then pay and take p2.
            Op::KfBriefTimed | Op::KfCancelBriefing | Op::KfBriefGeneral | Op::KfCancelGeneral => {
                let which = usize::from(matches!(op, Op::KfBriefGeneral | Op::KfCancelGeneral));
                let on = matches!(op, Op::KfBriefTimed | Op::KfBriefGeneral);
                let frames = if on {
                    p4.saturating_mul(KF_FRAMES_PER_SECOND).max(0)
                } else {
                    -1
                };
                w.kf_clock(which, frames);
                if op == Op::KfBriefTimed {
                    w.say_voice(crate::audio::voice::FRENZY);
                }
                self.log
                    .push(format!("mission: frenzy clock {which} := {frames}"));
                // p5 is the clock's text key (2502, 3502), never paid.
                self.success(slot)
            }
            // Is p1's position inside the player's view? Then pay
            // and take p2, otherwise p3. The original tests it in pixels against
            // the rectangle in his player record. Positions are in whole pixels.
            // PLAYER_ARE_BOTH_ONSCREEN is the same test, of a car or the car
            // its person sits in (AmiGTA1, from the original's routine):
            // [1]'s `5270` waits while the car is in view, then
            // `KILL_CAR` takes it away.
            Op::GeneralOnscreen | Op::PlayerAreBothOnscreen => {
                if self
                    .target_pixels(p1, w)
                    .is_some_and(|[x, y, _]| w.player_view().shows(x, y))
                {
                    self.paid(slot, w)
                } else {
                    self.failure(slot)
                }
            }
            // KILL_CAR car: p1's car is taken out of the world, no wreck and
            // no score, as `PARK`'s garage takes one. While he drives it, it
            // is left alone (AmiGTA1). It stays bound, so `IS_GOAL_DEAD` and
            // `DESTROY` count it gone. An unmade car changes nothing. Pays
            // p5, takes p2.
            Op::KillCar => {
                if let Some(i) = self.bound_car(self.decl_index(p1)) {
                    let car = self.cars[i];
                    if w.player_car() == Some(car) {
                        self.log
                            .push(format!("mission: car {p1} is his: left alone"));
                    } else {
                        self.seated_police.remove(&car);
                        w.car_remove(car);
                        self.log.push(format!("mission: car {p1} taken away"));
                    }
                }
                self.paid(slot, w)
            }
            // FREEUP_CAR car: the script lets go of p1's car, unlocked and
            // no longer the mission's, as `RESET` leaves a temporary one
            // (AmiGTA1's `car_release`). It stays bound: the stock scripts
            // free a car its driver has just left and still watch it with
            // `IS_GOAL_DEAD`. Pays p5, takes p2.
            Op::FreeupCar => {
                if let Some(i) = self.bound_car(self.decl_index(p1)) {
                    w.car_unmark(self.cars[i]);
                    self.log.push(format!("mission: car {p1} let go"));
                }
                self.paid(slot, w)
            }
            // RED_ARROW who: the second arrow, drawn in player 2's colours.
            // It points at a fixed point: where p1 is as the command runs (a
            // made pedestrian where he stands now, otherwise its
            // declaration's place, a block's centre), and does not follow
            // (AmiGTA1). `RED_ARROW -1` leaves it alone and puts the first
            // arrow out instead. Pays p5, takes p2.
            Op::RedArrow => {
                if p1 < 0 {
                    self.arrow = None;
                } else if let Some([x, y, z]) = self.walk_point(p1, w) {
                    let (at, from) = self.red_arrow.map_or((None, (0, 0)), |a| (a.at, a.from));
                    self.red_arrow = Some(Arrow {
                        follows: Follows::Point,
                        target: [x << 16, y << 16, z << 16],
                        ease: 0,
                        at,
                        from,
                    });
                    self.log.push(format!("mission: red arrow at {p1}"));
                }
                self.paid(slot, w)
            }
            Op::RedArrowOff => {
                self.red_arrow = None;
                self.paid(slot, w)
            }
            // DROP_ON future: the object p1's `FUTURE` names (its first
            // number, in the style's object list: the drop-off marker in
            // GTA's scripts), put down half a block east and south of its
            // pixels (DOSBox-X). `DROP_ON` again puts the same one back.
            // Pays p5, takes p2.
            Op::DropOn => {
                let Some(at) = self.drop_point(p1) else {
                    return Step::Wait("DROP_ON of a declaration that is not a FUTURE");
                };
                let object = self.decls[self.decl_index(p1)].handle;
                match self.drops.iter_mut().find(|o| o.label == p1) {
                    Some(o) => o.gone = false,
                    None => self.drops.push(DropOff {
                        label: p1,
                        at,
                        object,
                        turn: 0,
                        gone: false,
                    }),
                }
                self.log.push(format!(
                    "mission: drop-off {p1} put down at ({}, {})",
                    at[0], at[1]
                ));
                self.paid(slot, w)
            }
            // MAKEOBJ future _ _ turn: the object p1's `FUTURE` names (its
            // first number), put down at the `FUTURE`'s exact pixels, as an
            // `OBJECT` declaration stands, and turned by p4, not by the
            // `FUTURE`'s own turn (DOSBox-X, docs/M6B_PROBES.md, MAKEOBJ).
            // `ARROW`, `LOCATE`, `KILL_OBJ` and `KILL_DROP` then find it by
            // p1. `MAKEOBJ` again puts the same one back (AmiGTA1). Pays
            // p5, takes p2.
            Op::Makeobj => {
                let Some(d) = self
                    .decl_labels
                    .get(&p1)
                    .map(|&i| &self.decls[i])
                    .filter(|d| d.kind == Some(DeclKind::Future))
                else {
                    return Step::Wait("MAKEOBJ of a declaration that is not a FUTURE");
                };
                let (at, object) = (d.pos, d.handle);
                match self.objects.iter_mut().find(|o| o.label == p1) {
                    Some(o) => o.gone = false,
                    None => {
                        if !object_fits(at, object) {
                            return Step::Wait("MAKEOBJ of a FUTURE off the map");
                        }
                        self.objects.push(MissionObject {
                            label: p1,
                            at,
                            object,
                            turn: p4,
                            gone: false,
                        });
                    }
                }
                self.log.push(format!(
                    "mission: object {p1} made at ({}, {})",
                    at[0], at[1]
                ));
                self.paid(slot, w)
            }
            // GOTO_DROPOFF future _ _ time: waits for him (on foot or in a
            // car) to reach p1's drop-off, within 16 of the original's
            // pixels on both axes, looking once every 8 frames; then pays
            // p5 and takes p2. With p4 above 0 it takes p3 after p4 × 8
            // frames, the pager's `TIME LEFT` (AmiGTA1; DOSBox-X: 56 is 19
            // seconds). The counter of 8 is the process's second counter.
            Op::GotoDropoff => {
                if self.procs[slot].state == 1 {
                    self.cur_x2 = 0;
                }
                let frames = p4.saturating_mul(i32::from(DROPOFF_EVERY));
                self.arm_timeout(slot, frames.min(i32::from(u16::MAX) - 5));
                if self.timeout_over(slot) {
                    self.log
                        .push(format!("mission: drop-off {p1} not reached in time"));
                    return self.failure(slot);
                }
                self.cur_x2 += 1;
                if self.cur_x2 < DROPOFF_EVERY {
                    return Step::Stay;
                }
                self.cur_x2 = 0;
                let (x, y, _) = w.player_pos();
                let (px, py) = (x >> 15, y >> 15);
                if self.drop_point(p1).is_some_and(|[dx, dy, _]| {
                    (dx - px).abs() <= DROPOFF_REACH && (dy - py).abs() <= DROPOFF_REACH
                }) {
                    self.log.push(format!("mission: drop-off {p1} reached"));
                    return self.paid(slot, w);
                }
                Step::Stay
            }
            // KILL_DROP future_or_object: p1's drop-off (or OBJECT) is taken away
            // and it takes p2, unpaid; with none put down it takes p3 (AmiGTA1;
            // DOSBox-X for OBJECT).
            Op::KillDrop => {
                if let Some(o) = self.drops.iter_mut().find(|o| o.label == p1) {
                    o.gone = true;
                    self.success(slot)
                } else if let Some(o) = self.objects.iter_mut().find(|o| o.label == p1) {
                    o.gone = true;
                    self.success(slot)
                } else {
                    self.failure(slot)
                }
            }
            // KILL_OBJ object: p1's object (DROP_ON or OBJECT) is taken away,
            // if it was put down. [1]'s `816 KILL_OBJ 140` names a bag never
            // put down. Pays p5, takes p2.
            Op::KillObj => {
                if let Some(o) = self.drops.iter_mut().find(|o| o.label == p1) {
                    o.gone = true;
                }
                if let Some(o) = self.objects.iter_mut().find(|o| o.label == p1) {
                    o.gone = true;
                }
                self.paid(slot, w)
            }
            // OBTAIN bag / THROW bag _ _ boat: he takes the money bag and
            // throws it to the boat. Nothing is drawn and nothing asked of
            // him: in DOSBox-X both ran within a frame or so of his arrival
            // at the drop-off, the boat 7 blocks off or the target car 75
            // (docs/M6B_PROBES.md, bag throw). Each pays p5 and takes p2.
            Op::Obtain | Op::Throw => {
                if op == Op::Throw {
                    self.log.push(format!("mission: bag {p1} thrown to {p4}"));
                }
                self.paid(slot, w)
            }
            // SETUP_REPO car _ _ owner: p1's car remembers its owner, the
            // `FUTUREPED` p4, in its turn (+8), which `PARKED_ON` has read
            // already (AmiGTA1, as the original keeps it). Takes p2 unpaid.
            Op::SetupRepo => {
                if let Some(&d) = self.decl_labels.get(&p1) {
                    self.decls[d].second = p4;
                }
                self.success(slot)
            }
            Op::DoRepo => self.do_repo(p, slot, ci, w),
            _ => Step::Wait("not ported yet"),
        }
    }

    /// Where `FUTURE` `label`'s drop-off stands, in the original's pixels:
    /// half a block east and south of its own pixels. `None` for any other
    /// kind.
    fn drop_point(&self, label: i32) -> Option<[i32; 3]> {
        let d = self.decls.get(*self.decl_labels.get(&label)?)?;
        if d.kind != Some(DeclKind::Future) {
            return None;
        }
        let [x, y, z] = original_pixels(d);
        Some([x + DROP_OFFSET, y + DROP_OFFSET, z])
    }

    /// `DO_REPO car _ _ wait`: waits for him to drive p1's car, then pays
    /// p5 and takes p2. Meanwhile its p4 counts down a frame at a time in
    /// the command itself, so a second run of the job finds it spent
    /// (AmiGTA1, as the original does). When it reaches 0 the car's owner
    /// (`SETUP_REPO`) is made where his `FUTUREPED` stands and walks to the
    /// car; there he gets in and drives it off as traffic. He can still be
    /// robbed of it. The state is 2 waiting, 3 once the owner walks, 4 once
    /// he drives.
    fn do_repo(&mut self, p: [i32; 5], slot: usize, ci: usize, w: &mut dyn ScriptWorld) -> Step {
        let p1 = p[0];
        let Some(&index) = self.decl_labels.get(&p1) else {
            return Step::Stay;
        };
        let Some(i) = self.bound_car(index) else {
            return Step::Stay;
        };
        let car = self.cars[i];
        if w.player_car() == Some(car) {
            self.log.push(format!("mission: he has repo car {p1}"));
            return self.paid(slot, w);
        }
        if self.procs[slot].state == 1 {
            self.procs[slot].state = 2;
        }
        let owner = self.decls[index].second;
        if self.cmds[ci].p[3] > 0 {
            self.cmds[ci].p[3] -= 1;
            if self.cmds[ci].p[3] == 0 && self.repo_owner_comes(owner, car, w) {
                self.procs[slot].state = 3;
            }
            return Step::Stay;
        }
        if self.procs[slot].state == 3
            && let Some(serial) = self.ped_on_foot(owner, w)
            && let Some((x, y)) = w.car_pos(car)
            && w.ped_at(serial, [x >> 16, y >> 16, 0])
        {
            w.ped_remove(serial);
            self.temporary_peds.retain(|&s| s != serial);
            self.ped_serials.remove(&owner);
            if let Some(&o) = self.decl_labels.get(&owner) {
                self.decls[o].handle = -1;
            }
            // Seated, he is the car's driver, as `GET_DRIVER_INFO` binds one.
            self.seated_drivers.insert(owner, car);
            w.car_driver_in(car);
            w.car_dummy_on(car);
            self.log
                .push(format!("mission: the owner drives repo car {p1} off"));
            self.procs[slot].state = 4;
        }
        Step::Stay
    }

    /// `DO_REPO`'s owner `owner` walks to `car`: made at his
    /// `FUTUREPED`'s place first, as `PED_ON` makes one with no remap,
    /// unless he is about already. False when he cannot be.
    fn repo_owner_comes(&mut self, owner: i32, car: u64, w: &mut dyn ScriptWorld) -> bool {
        let Some(&index) = self.decl_labels.get(&owner) else {
            return false;
        };
        let serial = match self.ped_on_foot(owner, w) {
            Some(serial) => serial,
            None => {
                let d = &self.decls[index];
                if d.kind != Some(DeclKind::Futureped) {
                    return false;
                }
                let turn = d.nums.get(1).copied().unwrap_or(0);
                let Some((ped, serial)) = w.ped_on(d.pos, turn, 0) else {
                    return false;
                };
                let d = &mut self.decls[index];
                d.kind = Some(DeclKind::Ped);
                d.handle = ped as i32;
                if d.flag == 0 {
                    self.temporary_peds.push(serial);
                }
                self.ped_serials.insert(owner, serial);
                serial
            }
        };
        let Some((x, y)) = w.car_pos(car) else {
            return false;
        };
        w.ped_sendto(serial, [x >> 16, y >> 16, 0], 0);
        self.log
            .push(format!("mission: owner {owner} walks back to his car"));
        true
    }

    /// `MPHONE`: p3 phones, labelled from p1 on, ring until he
    /// answers one or goes out of reach. It never pays.
    fn mphone(&mut self, p: [i32; 5], slot: usize, ci: usize, w: &mut dyn ScriptWorld) -> Step {
        let [first, _, count, _, _] = p;
        // Waiting by the phones, it is no job (any more).
        self.jobs &= !(1 << slot);
        if self.phone_lock {
            return Step::Stay;
        }
        let last = first.saturating_add(count.saturating_sub(1));
        let phones: Vec<usize> = self
            .decl_labels
            .range(first..=last.max(first))
            .filter(|&(_, &d)| count > 0 && self.decls[d].kind == Some(DeclKind::Telephone))
            .map(|(_, &d)| d)
            .collect();
        let Some(&first_phone) = phones.first() else {
            self.procs[slot].in_use = false;
            return Step::Moved;
        };
        // Arriving: the phones start ringing, unless another MPHONE's are.
        if self.procs[slot].state == 1 {
            self.procs[slot].state = 0;
            if !self.ringing {
                self.ringing = true;
                self.cmds[ci].p[3] = RING_START;
                self.phones_frame(&phones, 3);
                self.log
                    .push(format!("mission: phones {first} to {last} ring"));
            }
        }
        self.cmds[ci].p[3] = self.cmds[ci].p[3].saturating_sub(1);
        // More than 15 blocks from the first phone: they stop, and the
        // process frees its slot without re-arming its trigger.
        let (px, py, _) = w.player_pos();
        let block = self.decls[first_phone].pos;
        if !near(block, MPHONE_REACH, px >> 21, py >> 21) {
            self.phones_frame(&phones, 1);
            self.ringing = false;
            self.procs[slot].in_use = false;
            self.log
                .push("mission: he is out of the phones' reach; they stop ringing".into());
            return Step::Moved;
        }
        // Each phone in turn: a ring at 0 and at -10, which rocks it between
        // its frames 2 and 3, and the answer: he stands on foot
        // within 16 of the original's pixels of it.
        let ring = self.cmds[ci].p[3];
        let (hx, hy) = (px >> 15, py >> 15);
        let mut rang = None;
        let mut ring_block = None;
        for &d in &phones {
            let handle = self.decls[d].handle;
            if handle > -1 && (ring == 0 || ring == RING_SECOND) {
                rang = Some(ring);
                if let Some(p) = self.phone_mut(d) {
                    if ring_block.is_none() {
                        ring_block = Some(p.block);
                    }
                    p.frame = match p.frame {
                        2 => 3,
                        3 => 2,
                        f => f,
                    };
                }
            }
            let [x, y, _] = original_pixels(&self.decls[d]);
            let at = (x - hx).abs() < ANSWER_REACH_PX && (y - hy).abs() < ANSWER_REACH_PX;
            if at && handle > -1 && !self.phone_lock && w.player_on_foot() {
                self.phones_frame(&phones, 1);
                let offset = (self.decls[d].label - first) as usize;
                return self.answer(slot, ci, offset, d, w);
            }
        }
        if let Some(block) = ring_block {
            w.phone_sound(block);
        }
        match rang {
            Some(0) => self.cmds[ci].p[3] = -1,
            Some(_) => self.cmds[ci].p[3] = RING_START,
            None => {}
        }
        Step::Stay
    }

    /// `PARK`: he brings a car into p1's garage and leaves it
    /// there. The car being parked is the first one he sits in while the
    /// command runs; until he is out of it, he must stay in it. By the
    /// process's state:
    /// 1. Arriving: on to 2. (For a `PARK` without p3, the original also
    ///    does more when the car is in its trigger's area; not yet specified.)
    /// 2. Once the car is inside the door's block by half its length,
    ///    coming in from p4's side, the game takes it over and he gets out
    ///    and walks to a point just outside the door (the walk was hidden
    ///    from the probe; by the owner's call ppc-sim stands him there at
    ///    once, facing away: [`ScriptWorld::park_walk_out`]).
    /// 3. Once he is out of it, the door shuts, the car is no
    ///    longer the mission's and goes 10 frames later, and the command
    ///    pays p5 and takes p2. (The original pushes a car that rolled back
    ///    out in again first, and does more besides; not yet specified.)
    fn park(&mut self, p: [i32; 5], slot: usize, w: &mut dyn ScriptWorld) -> Step {
        let [p1, _, _, p4, _] = p;
        let decl = self.decl_index(p1);
        let Some(k) = self.doors.iter().position(|door| door.decl == decl) else {
            return Step::Stay;
        };
        if !(0..=3).contains(&p4) {
            return Step::Stay;
        }
        let state = self.procs[slot].state;
        let car = match self.park_car {
            None => match w.player_car() {
                Some(car) => {
                    self.park_car = Some(car);
                    car
                }
                None => return Step::Stay,
            },
            Some(car) => {
                if state < 3 && w.player_car() != Some(car) {
                    return Step::Stay;
                }
                car
            }
        };
        match state {
            1 => {
                self.procs[slot].state = 2;
                Step::Stay
            }
            2 => {
                let (Some((x, y)), Some(length)) = (w.car_pos(car), w.car_length(car)) else {
                    return Step::Stay;
                };
                let [bx, by, _] = self.doors[k].place.block;
                let (dx, dy) = (bx * 64, by * 64);
                if !park_inside(p4, (x >> 16, y >> 16), length, (dx, dy)) {
                    return Step::Stay;
                }
                // The way he faces, for p4 0 to 3.
                const TURN: [i32; 4] = [0, 768, 512, 256];
                let at = match p4 {
                    0 => (dx + 32, dy + 74),
                    1 => (dx - 10, dy + 32),
                    2 => (dx + 32, dy - 10),
                    _ => (dx + 74, dy + 32),
                };
                if w.player_in_car().is_some() && !w.park_walk_out(at, TURN[p4 as usize]) {
                    return Step::Stay;
                }
                self.log.push(format!("mission: car parked at door {p1}"));
                self.procs[slot].state = 3;
                Step::Stay
            }
            3 => {
                if w.player_in_car().is_some() {
                    return Step::Stay;
                }
                self.door_close(k, w);
                w.car_unmark(car);
                self.schedule(10, Event::RemoveCar(car));
                self.park_car = None;
                self.paid(slot, w)
            }
            _ => Step::Stay,
        }
    }

    /// `P_BRIEF` and `P_BRIEF_TIMED`: text `key` on the pager, with `secs`
    /// counting down beside it, then on by p2 without pay. A key below 1000
    /// stops the original (error -246); the original's pager layout is not
    /// yet specified, so this is AmiGTA1's pager.
    fn pager(&mut self, key: i32, secs: Option<i32>, slot: usize) -> Step {
        if key < FIRST_BRIEF_KEY {
            return Step::Wait("a pager text of a key below 1000: the original stops here");
        }
        self.briefs.push(Brief::Pager { key, secs });
        self.log.push(match secs {
            Some(s) => format!("mission: pager {key}, {s} seconds"),
            None => format!("mission: pager {key}"),
        });
        self.success(slot)
    }

    /// `ANSWER`: p1's phone rings for him alone, and he has until
    /// it has rung p4 times to pick it up. It never pays: arriving, it
    /// writes 1 into its own p5.
    /// - Arriving, the process's state becomes p4 + 10, its count of rings
    ///   to go, and the phone shows frame 2.
    /// - The process's second counter waits out the frames between rings.
    ///   At 0 the phone rings (its frame rocks between 2 and 3 and
    ///   the ring sounds), the counter is set to 50 and the count goes down
    ///   by one: a ring every 51 frames. The ring that brings the count to
    ///   10 is the last: the phone goes still (frame 1) and the process
    ///   takes p3.
    /// - He answers it on foot within 16 of the original's pixels of it on
    ///   both axes (and his ped's +0x66 not 6 or 7): it goes still
    ///   and the process takes p2. Unlike `MPHONE`'s phones, it keeps its
    ///   handle, and the phone lock is neither read nor set.
    ///
    /// Not yet specified: what the original does on arriving and stopping. For a phone
    /// with a number (its +8 above 0) the original also checks
    /// him each frame, and may then take p3 for an answer; no `ANSWER` in
    /// GTA's scripts names one, so that waits.
    fn answer_call(
        &mut self,
        p: [i32; 5],
        slot: usize,
        ci: usize,
        w: &mut dyn ScriptWorld,
    ) -> Step {
        const RING_FRAMES: i16 = 50;
        const RUNG_OUT: u16 = 10;
        let [p1, _, _, p4, _] = p;
        let d = self.decl_index(p1);
        if self.decls[d].kind != Some(DeclKind::Telephone) {
            return Step::Wait(
                "ANSWER of a declaration that is not a TELEPHONE: the original reads it as one",
            );
        }
        if self.decls[d].second > 0 {
            return Step::Wait(
                "ANSWER of a phone with a number: the original's extra check of him is not yet specified",
            );
        }
        if self.decls[d].handle < 0 {
            return Step::Wait(
                "ANSWER of a phone with no handle: the original hands its routines -1",
            );
        }
        if self.procs[slot].state == 1 {
            // A word, as the original keeps it.
            self.procs[slot].state = (p4 + 10) as u16;
            self.phones_frame(&[d], 2);
            self.cmds[ci].p[4] = 1;
            self.log.push(format!("mission: phone {p1} rings for him"));
        }
        if self.cur_x2 != 0 {
            self.cur_x2 -= 1;
        } else {
            if let Some(ph) = self.phone_mut(d) {
                ph.frame = match ph.frame {
                    2 => 3,
                    3 => 2,
                    f => f,
                };
                let block = ph.block;
                w.phone_sound(block);
            }
            self.cur_x2 = RING_FRAMES;
            let count = self.procs[slot].state.wrapping_sub(1);
            self.procs[slot].state = count;
            if count == RUNG_OUT {
                self.phones_frame(&[d], 1);
                self.log.push(format!("mission: phone {p1} rang out"));
                return self.failure(slot);
            }
        }
        let [x, y, _] = original_pixels(&self.decls[d]);
        let (px, py, _) = w.player_pos();
        let (hx, hy) = (px >> 15, py >> 15);
        if (x - hx).abs() < ANSWER_REACH_PX
            && (y - hy).abs() < ANSWER_REACH_PX
            && w.player_on_foot()
        {
            self.phones_frame(&[d], 1);
            self.log.push(format!("mission: phone {p1} answered"));
            self.jobs |= 1 << slot;
            return self.success(slot);
        }
        Step::Stay
    }

    /// He answered the `i`th phone, `d`. Every other process ends
    /// and the clean-ups run, as for `RESET`. The process moves on by p2,
    /// then `i` commands further, so each phone has its own line. That phone
    /// rings no more, and the phone lock is on for 250 frames.
    fn answer(
        &mut self,
        slot: usize,
        ci: usize,
        i: usize,
        d: usize,
        w: &mut dyn ScriptWorld,
    ) -> Step {
        self.end_others(slot);
        self.clean_up(w);
        self.briefs.push(Brief::Clear);
        let s = self.advance(slot, self.cmds[ci].p[1]);
        if self.procs[slot].in_use {
            self.procs[slot].cmd += i;
            self.jobs |= 1 << slot;
        }
        self.decls[d].handle = -1;
        self.ringing = false;
        self.schedule(PHONE_LOCK_FRAMES, Event::PhoneLockOver);
        self.phone_lock = true;
        self.log
            .push(format!("mission: phone {} answered", self.decls[d].label));
        s
    }

    /// Everything that decides later frames.
    pub fn sim_hash(&self, h: &mut StateHasher) {
        h.bool(self.started);
        for p in &self.procs {
            h.bool(p.in_use);
            if p.in_use {
                h.u32(p.cmd as u32);
                h.u32(u32::from(p.state));
                h.i32(p.trigger);
                h.i32(p.parent);
            }
            h.i32(p.keep);
            h.i32(i32::from(p.x2));
        }
        for t in &self.triggers {
            h.u8(t.state as u8);
            h.i32(t.kill);
        }
        for d in &self.decls {
            h.i32(d.handle);
            h.i32(d.second);
            if d.pixel_car {
                h.u8(117);
            }
        }
        for c in &self.cmds {
            for v in c.p {
                h.i32(v);
            }
        }
        for r in &self.kicks {
            for v in r {
                h.i32(*v);
            }
        }
        if self.cranes.iter().any(super::crane::Crane::active) {
            h.bytes(b"CRN1");
            h.bytes(&bincode::serialize(&self.cranes).expect("crane state serializes"));
        }
        if self.freeze_timer != 0 {
            h.bytes(b"FRZ1");
            h.i32(self.freeze_timer);
        }
        for (slot, source) in self.bank_alarms.iter().enumerate() {
            if let Some(position) = source {
                h.u8(slot as u8);
                for &pixel in position {
                    h.i32(pixel);
                }
            }
        }
        if !self.ped_serials.is_empty() {
            h.bytes(b"RMP1");
            for (&label, &serial) in &self.ped_serials {
                h.i32(label);
                h.bytes(&serial.to_le_bytes());
            }
        }
        if !self.seated_drivers.is_empty() {
            h.bytes(b"DRV1");
            for (&label, &serial) in &self.seated_drivers {
                h.i32(label);
                h.bytes(&serial.to_le_bytes());
            }
        }
        if !self.boarded_cars.is_empty() {
            h.bytes(b"DDO1");
            for car in &self.boarded_cars {
                h.bytes(&car.to_le_bytes());
            }
        }
        if !self.boarding.is_empty() {
            h.bytes(b"BRD1");
            for (&label, &(car, serial)) in &self.boarding {
                h.i32(label);
                h.i32(car);
                h.bytes(&serial.to_le_bytes());
            }
        }
        if !self.damage_latch.is_empty() {
            h.bytes(b"DML1");
            for (&t, &car) in &self.damage_latch {
                h.i32(t as i32);
                h.bytes(&car.to_le_bytes());
            }
        }
        if !self.carwait_still.is_empty() {
            h.bytes(b"CWT1");
            for (&t, &n) in &self.carwait_still {
                h.i32(t as i32);
                h.i32(n as i32);
            }
        }
        if !self.passengers.is_empty() {
            h.bytes(b"PAS1");
            for (&label, &serial) in &self.passengers {
                h.i32(label);
                h.bytes(&serial.to_le_bytes());
            }
        }
        for &serial in &self.temporary_peds {
            h.bytes(&serial.to_le_bytes());
        }
        if let Some(car) = self.last_player_car {
            h.bytes(b"LCAR");
            h.bytes(&car.to_le_bytes());
        }
        for &index in &self.car_aliases {
            h.bytes(b"CREF");
            h.u32(index as u32);
        }
        for &c in &self.cars {
            h.bytes(&c.to_le_bytes());
        }
        match self.arrow {
            Some(a) => {
                h.bool(true);
                h.i32(match a.follows {
                    Follows::Point => -1,
                    Follows::Car(i) => i as i32,
                    Follows::Ped(_) => -2,
                    Follows::Driver(_) => -3,
                });
                if let Follows::Driver(serial) = a.follows {
                    h.bytes(&serial.to_le_bytes());
                }
                if let Follows::Ped(i) = a.follows {
                    h.u32(i as u32);
                }
                for v in a.target {
                    h.i32(v);
                }
                h.i32(a.ease);
                for v in a.at.map_or([0; 3], |(x, y, t)| [x, y, t]) {
                    h.i32(v);
                }
            }
            None => h.bool(false),
        }
        for d in &self.doors {
            h.u8(d.state as u8);
            h.bool(d.on);
            h.u8(d.frame);
            match d.anim {
                Some(a) => {
                    h.bool(a.opening);
                    h.u8(a.step);
                    h.u8(a.count);
                }
                None => h.u8(0xff),
            }
        }
        for p in &self.phones {
            h.u8(p.frame);
        }
        h.bool(self.ringing);
        h.bool(self.phone_lock);
        // Only when set, so hashes from before job tracking stand.
        if self.jobs != 0 {
            h.u32(self.jobs);
        }
        h.u32(self.clock);
        for &(due, e) in &self.events {
            h.u32(due);
            match e {
                Event::StartupSound => h.u8(0),
                Event::PhoneLockOver => h.u8(1),
                Event::RemoveCar(car) => {
                    h.u8(2);
                    h.bytes(&car.to_le_bytes());
                }
            }
        }
        h.bytes(&self.park_car.unwrap_or(0).to_le_bytes());
        // Only when there, so hashes from before them stand.
        if let Some(a) = self.red_arrow {
            h.bytes(b"RED1");
            for v in a.target {
                h.i32(v);
            }
            h.i32(a.ease);
            for v in a.at.map_or([0; 3], |(x, y, t)| [x, y, t]) {
                h.i32(v);
            }
        }
        if !self.drops.is_empty() {
            h.bytes(b"DRP1");
            for o in &self.drops {
                h.i32(o.label);
                for v in o.at {
                    h.i32(v);
                }
                h.i32(o.object);
                h.i32(o.turn);
                h.bool(o.gone);
            }
        }
        if !self.objects.is_empty() {
            h.bytes(b"OBJ1");
            for o in &self.objects {
                h.i32(o.label);
                for v in o.at {
                    h.i32(v);
                }
                h.i32(o.object);
                h.i32(o.turn);
                h.bool(o.gone);
            }
        }
        if !self.expl_ped_cars.is_empty() {
            h.bytes(b"EXP1");
            for car in &self.expl_ped_cars {
                h.bytes(&car.to_le_bytes());
            }
        }
        if !self.seated_police.is_empty() {
            h.bytes(b"POL1");
            for &car in &self.seated_police {
                h.bytes(&car.to_le_bytes());
            }
        }
    }
}

/// `PARK`'s test: is the car at
/// `(x, y)` (whole pixels) inside the door's block at `(dx, dy)` by half its
/// length (32 pixels, or 64 for one longer than a block), coming in from
/// p4's side, and no more than 3 blocks past it, and within 64 pixels of its
/// line? p4 0 comes in northwards, 1 eastwards, 2 southwards, 3 westwards.
fn park_inside(p4: i32, (x, y): (i32, i32), length: i32, (dx, dy): (i32, i32)) -> bool {
    let half = if length > 64 { 64 } else { 32 };
    let (bx, by) = (x >> 6, y >> 6);
    let along_x = (dx - 64..=dx + 64).contains(&x);
    let along_y = (dy - 64..=dy + 64).contains(&y);
    match p4 {
        0 => y < dy + 64 - half && by > (dy >> 6) - 3 && along_x,
        1 => x > dx + half && bx < (dx >> 6) + 3 && along_y,
        2 => y > dy + half && by < (dy >> 6) + 3 && along_x,
        _ => x < dx + 64 - half && bx > (dx >> 6) - 3 && along_y,
    }
}

/// An arrow's frame, its target read: it points from the player towards
/// the target and stands a margin plus a quarter of the camera's depth out
/// from him. While the target is in his view it eases further out, 8
/// pixels a frame, until it stands the margin short of the target; out of
/// view it eases back to 0.
fn ease_arrow(arrow: &mut Arrow, w: &dyn ScriptWorld) {
    use ppc_fixed::dos_trig::{cos, sin, towards};
    let v = w.player_view();
    let (px, py) = v.at;
    let [tx, ty, _] = arrow.target;
    let (m, q) = (ARROW_MARGIN, v.depth >> 2);
    let a = towards((px, py), (tx, ty));
    if v.shows(tx >> 16, ty >> 16) {
        let ady = ((py >> 16) - (ty >> 16)).abs() - m;
        let adx = ((px >> 16) - (tx >> 16)).abs() - m;
        let d = adx.max(ady).max(0) - m;
        if d > arrow.ease + m + q {
            arrow.ease += ARROW_EASE_STEP;
        } else {
            arrow.ease = d - q;
        }
    } else if arrow.ease > 0 {
        arrow.ease = (arrow.ease - ARROW_EASE_STEP).max(0);
    } else {
        arrow.ease = 0;
    }
    let r = arrow.ease + m + q;
    arrow.from = (px, py);
    arrow.at = Some((
        px.wrapping_sub(sin(a).wrapping_mul(r)),
        py.wrapping_sub(cos(a).wrapping_mul(r)),
        a,
    ));
}

/// Is block `(bx, by)` within `r` blocks of `block` on both axes, edges
/// included?
fn near(block: [i32; 3], r: i32, bx: i32, by: i32) -> bool {
    let [x, y, _] = block;
    (x - r..=x + r).contains(&bx) && (y - r..=y + r).contains(&by)
}

/// The trigger type a declaration kind's loader makes,
/// by kind (`docs/MISSION_VM.md`, "Triggers").
/// `CARWAIT_TRIG` picks its type from the declaration it watches,
/// not decoded; it is given [`TYPE_CARWAIT_TRIG`].
fn trigger_type(k: DeclKind) -> Option<u8> {
    use DeclKind as K;
    Some(match k {
        K::Spray => 3,
        K::Trigger => 4,
        K::Bombshop => 8,
        K::Cartrigger => 9,
        K::Onetrigger => 10,
        K::MovingTrig => TYPE_MOVING_TRIG,
        K::Mphones => 12,
        K::PhoneTogg => 13,
        K::DumMissionTrig => 14,
        K::CorrectModTrig => TYPE_CORRECT_MOD_TRIG,
        K::CorrectCarTrig => 16,
        K::ClockStart => 17,
        K::ClockStop => 18,
        K::MidpointMulti => 19,
        K::FinalMulti => 20,
        K::DumPedBlockTrig => TYPE_DUM_PED_BLOCK_TRIG,
        K::MovingTrigHired => TYPE_MOVING_TRIG_HIRED,
        K::CarbombTrig => TYPE_CARBOMB_TRIG,
        K::DamageTrig => 25,
        K::GunTrig => 26,
        K::GunScreenTrig => 27,
        K::CardestroyTrig => 28,
        K::PedcarTrig => TYPE_PEDCAR_TRIG,
        K::CannonStart => 31,
        K::CarstuckTrig => TYPE_CARSTUCK_TRIG,
        K::AltDamageTrig => 33,
        K::CarwaitTrig => TYPE_CARWAIT_TRIG,
        _ => return None,
    })
}

/// Whether style object `object` can stand at `at`, in the original's pixels
/// (`z` counting down from the top of the 6-layer map): inside the city and
/// a real object.
fn object_fits([x, y, z]: [i32; 3], object: i32) -> bool {
    (0..256 * 64).contains(&x)
        && (0..256 * 64).contains(&y)
        && (0..=6 * 64).contains(&z)
        && object >= 0
}

/// A declaration's position in the original's pixels (64 to a block):
/// most kinds are written in blocks; these few in pixels (AmiGTA1's
/// `gta_script_is_block`). A `TELEPHONE`'s the loader moves to its block's
/// centre, and its position reads back as that.
fn original_pixels(d: &Decl) -> [i32; 3] {
    use DeclKind as K;
    if d.kind == Some(K::Telephone) {
        let [x, y, z] = d.pos;
        return [x * 64 + 32, y * 64 + 32, z * 64];
    }
    let pixels = matches!(
        d.kind,
        Some(
            K::Crane
                | K::Target
                | K::Futureped
                | K::Ped
                | K::Object
                | K::Future
                | K::ParkedPixels
                | K::ChopperEndpoint
        )
    );
    if pixels || d.pixel_car {
        d.pos
    } else {
        d.pos.map(|v| v * 64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A world with nothing in it but the player's block (he stands at its
    /// centre, or at `at` in the original's pixels), his car, his score, what
    /// is on screen and the crates: `(block, kind, amount)`.
    #[derive(Default)]
    struct Fake {
        block: Option<(i32, i32)>,
        at: Option<(i32, i32)>,
        car: Option<u8>,
        paid: Vec<i32>,
        lives: i32,
        steal_sounds: usize,
        target: bool,
        score: i64,
        wanted: bool,
        head_increments: Vec<i32>,
        train: Option<usize>,
        wrecks: Vec<usize>,
        crates: Vec<([i32; 3], i32, i32)>,
        /// The camera's depth, if not at rest (80).
        depth: Option<i32>,
        /// The pedestrian position from the original-game arrow probe.
        ped: Option<[i32; 3]>,
        /// The cars `car_on` made.
        made: Vec<FakeCar>,
        /// The car he is at the wheel of.
        driving: Option<u64>,
        colour: Option<i32>,
        /// `car_on` makes nothing.
        no_room: bool,
        /// His ped is in a car of this model.
        in_car: Option<u8>,
        /// His health, if not 100.
        health: Option<i32>,
        arrested: bool,
        /// What the doors asked of the map, in order.
        doors: Vec<String>,
        /// Blocks at which a payphone rang, in order.
        phone_rings: Vec<[i32; 3]>,
        /// What `PARK` did with the car and him.
        parked: Vec<String>,
        /// `ped_on` makes a pedestrian in slot 0, serials from 9000.
        spawns_peds: bool,
        peds_made: u64,
        /// Serials of the pedestrians who are dead or gone.
        dead_peds: Vec<u64>,
        /// Handles of the made cars that are moving; the rest stand still.
        moving: Vec<u64>,
        /// Handles of the made cars standing on a road; the rest are off it.
        on_road: Vec<u64>,
        /// Serials of the pedestrians lying on the ground alive.
        stunned: Vec<u64>,
        /// Who killed whom, by serial.
        killers: Vec<(u64, Killer)>,
        /// What `ped_type` was asked, in order.
        ped_types: Vec<(u64, i32, PedGoal)>,
        /// Where `ped_sendto` sent whom, in order.
        sent: Vec<(u64, [i32; 3])>,
        /// Pedestrians `ped_remove` took away.
        removed: Vec<u64>,
        /// Pedestrians `ped_at` finds at their point.
        arrived: Vec<u64>,
        /// What `ped_speed` was asked, in order.
        speeds: Vec<(u64, i32)>,
        weapons: Vec<(u64, i32)>,
        police: Vec<u64>,
        robberies: usize,
        /// What `car_lock` was asked, in order.
        locks: Vec<(u64, bool)>,
        /// What `car_invuln` was asked, in order.
        invulns: Vec<(u64, bool)>,
        /// What `car_hunt` was asked (car, mode), in order.
        hunts: Vec<(u64, i32)>,
        /// The cars `car_explode` blew up, in order.
        exploded: Vec<u64>,
        repaints: Vec<(u64, i32)>,
        /// The cars `car_dummy_on` sent off as traffic, in order.
        dummied: Vec<u64>,
        /// The bombs `car_setbomb` fitted (car, kind), in order.
        bombs: Vec<(u64, i32)>,
        /// The `bomb_message`s shown (true for `bomb_on`), in order.
        bomb_texts: Vec<bool>,
        /// What `freeze_enter` was told (true for frozen), in order.
        freezes: Vec<bool>,
        /// Where `car_sendto` sent which car, in order.
        cars_sent: Vec<(u64, i32, i32)>,
        /// The cars `car_driver_in` sat a driver in, in order.
        drivers_in: Vec<u64>,
        /// What `map_type` and `map_face` were asked, in order.
        map_edits: Vec<String>,
        /// The voice's lines, in order.
        voices: Vec<u8>,
        /// What `kf_clock` was asked, in order.
        kf_clocks: Vec<(usize, i32)>,
        /// How many times `stop_endless` was asked.
        endless_stopped: usize,
        /// The model car session, and whether `model_start` may begin one.
        model: Option<ModelState>,
        model_ready: bool,
        model_starts: usize,
        model_returns: usize,
        /// He fired a gun this frame.
        fired: bool,
        /// Type-2 drivers to seat next frame (slot, serial, car): each car
        /// then has a driver at its wheel.
        boards: Vec<(usize, u64, u64)>,
    }

    /// A car `car_on` made: its handle, what it was asked for, and where it
    /// is now (the original's pixels, 16.16).
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct FakeCar {
        handle: u64,
        model: i32,
        block: [i32; 3],
        turn: i32,
        at: (i32, i32),
        /// 100 less its damage; 0 written off.
        health: i32,
    }

    impl ScriptWorld for Fake {
        fn player_pos(&self) -> (i32, i32, i32) {
            if let Some((x, y)) = self.at {
                return (x << 15, y << 15, 2);
            }
            let (x, y) = self.block.unwrap_or_default();
            ((x << 21) + (1 << 20), (y << 21) + (1 << 20), 2)
        }
        fn player_on_foot(&self) -> bool {
            self.car.is_none()
        }
        /// The camera on him: at rest, 522 by 390 pixels round him.
        fn player_view(&self) -> crate::script_world::PlayerView {
            let (x, y, _) = self.player_pos();
            let (x, y) = (x << 1, y << 1);
            let depth = self.depth.unwrap_or(80);
            crate::script_world::PlayerView {
                at: (x, y),
                rect: crate::script_world::PlayerView::rect_round((x >> 16, y >> 16), depth, 284),
                depth,
            }
        }
        fn trigger_block(&self) -> Option<(i32, i32)> {
            match self.at {
                Some((x, y)) => Some((x >> 6, y >> 6)),
                None => self.block,
            }
        }
        fn trigger_car_model(&self) -> Option<u8> {
            self.car
        }
        fn player_fired(&self) -> bool {
            self.fired
        }
        fn pay(&mut self, points: i32) {
            self.paid.push(points);
        }
        fn score(&self) -> i64 {
            self.score
        }
        fn add_life(&mut self) {
            self.lives += 1;
        }
        fn inc_heads(&mut self, count: i32) {
            self.head_increments.push(count);
        }
        fn bank_robbery(&mut self) {
            self.robberies += 1;
        }
        fn drop_wanted_level(&mut self) {
            self.wanted = false;
        }
        fn player_train(&self) -> Option<usize> {
            self.train
        }
        fn wreck_train(&mut self, train: usize) {
            self.wrecks.push(train);
        }
        fn target_reached(&self) -> bool {
            self.target
        }
        fn powerup_on(&mut self, block: [i32; 3], kind: i32, amount: i32) -> bool {
            self.crates.push((block, kind, amount));
            true
        }
        fn powerup_off(&mut self, bx: i32, by: i32) -> bool {
            let at = self.crates.iter().position(|c| c.0[..2] == [bx, by]);
            at.map(|i| self.crates.remove(i)).is_some()
        }
        fn powerup_there(&self, bx: i32, by: i32) -> bool {
            self.crates.iter().any(|c| c.0[..2] == [bx, by])
        }
        fn ped_on(&mut self, _: [i32; 3], _: i32, _: i32) -> Option<(usize, u64)> {
            if !self.spawns_peds {
                return None;
            }
            self.peds_made += 1;
            Some((0, 9000 + self.peds_made))
        }
        fn ped_pos(&self, slot: usize) -> Option<[i32; 3]> {
            if slot == 0 { self.ped } else { None }
        }
        /// As the world's: a serial the pool no longer holds is dead.
        fn ped_dead(&self, serial: u64) -> bool {
            self.dead_peds.contains(&serial) || self.removed.contains(&serial)
        }
        fn ped_killer(&self, serial: u64) -> Option<Killer> {
            self.killers.iter().find(|k| k.0 == serial).map(|k| k.1)
        }
        fn ped_stunned(&self, serial: u64) -> bool {
            self.stunned.contains(&serial) && !self.ped_dead(serial)
        }
        fn ped_remove(&mut self, serial: u64) {
            self.removed.push(serial);
        }
        fn ped_remap(&mut self, _: u64, _: i32) {}
        fn ped_type(&mut self, serial: u64, ty: i32, goal: PedGoal) {
            self.ped_types.push((serial, ty, goal));
        }
        fn board_mission_drivers(&mut self) -> Vec<(usize, u64, u64)> {
            let boards = std::mem::take(&mut self.boards);
            self.drivers_in
                .extend(boards.iter().map(|&(_, _, car)| car));
            boards
        }
        fn ped_sendto(&mut self, serial: u64, at: [i32; 3], _: i32) {
            self.sent.push((serial, at));
        }
        fn ped_at(&self, serial: u64, _: [i32; 3]) -> bool {
            self.arrived.contains(&serial)
        }
        fn ped_weapon(&mut self, serial: u64, weapon: i32) {
            self.weapons.push((serial, weapon));
        }
        fn ped_police(&mut self, serial: u64) {
            self.police.push(serial);
        }
        fn ped_speed(&mut self, serial: u64, speed: i32) {
            self.speeds.push((serial, speed));
        }
        fn car_on(&mut self, model: i32, block: [i32; 3], turn: i32) -> Option<u64> {
            if self.no_room {
                return None;
            }
            let handle = 7000 + self.made.len() as u64;
            let [bx, by, _] = block;
            self.made.push(FakeCar {
                handle,
                model,
                block,
                turn,
                at: ((bx * 64 + 32) << 16, (by * 64 + 32) << 16),
                health: 100,
            });
            Some(handle)
        }
        fn driver_out(&mut self, car: u64) -> DriverExit {
            if let Some(pos) = self.drivers_in.iter().position(|&c| c == car) {
                self.drivers_in.remove(pos);
                self.peds_made += 1;
                DriverExit::OnFoot {
                    slot: 0,
                    serial: 9000 + self.peds_made,
                }
            } else {
                DriverExit::NoDriver
            }
        }
        fn driver_model(&self, car: u64) -> Option<u8> {
            self.drivers_in
                .contains(&car)
                .then(|| self.car_model(car))
                .flatten()
        }
        fn car_model(&self, car: u64) -> Option<u8> {
            let c = self.made.iter().find(|c| c.handle == car)?;
            u8::try_from(c.model).ok()
        }
        fn car_back_door(&self, car: u64) -> bool {
            // The taxi, as in the style's table; the Bulldog has none.
            self.car_model(car) == Some(22)
        }
        fn car_pos(&self, car: u64) -> Option<(i32, i32)> {
            self.made.iter().find(|c| c.handle == car).map(|c| c.at)
        }
        fn player_car_colour(&self) -> Option<i32> {
            self.colour
        }
        fn player_car(&self) -> Option<u64> {
            self.driving
        }
        fn car_health(&self, car: u64) -> i32 {
            self.made
                .iter()
                .find(|c| c.handle == car)
                .map_or(0, |c| c.health)
        }
        fn car_still(&self, car: u64) -> bool {
            self.made.iter().any(|c| c.handle == car) && !self.moving.contains(&car)
        }
        fn car_off_road(&self, car: u64) -> bool {
            self.made.iter().any(|c| c.handle == car) && !self.on_road.contains(&car)
        }
        fn player_in_car(&self) -> Option<u8> {
            self.in_car
        }
        fn player_arrested(&self) -> bool {
            self.arrested
        }

        fn player_health(&self) -> i32 {
            self.health.unwrap_or(100)
        }
        fn door_build(&mut self, d: &DoorPlace) {
            self.doors
                .push(format!("build {:?} {} {}", d.block, d.facing, d.lid));
        }
        fn door_wall(&mut self, _: &DoorPlace, solid: bool) {
            self.doors.push(format!("wall {solid}"));
        }
        fn door_field(&mut self, _: &DoorPlace) {
            self.doors.push("field".into());
        }
        fn steal_sound(&mut self) {
            self.steal_sounds += 1;
        }
        fn door_sound(&mut self, _: &DoorPlace) {
            self.doors.push("sound".into());
        }
        fn phone_sound(&mut self, block: [i32; 3]) {
            self.phone_rings.push(block);
        }
        /// The last bomb `car_setbomb` fitted the car is not kind 0.
        fn export_bombed(&self, car: u64) -> bool {
            self.bombs
                .iter()
                .rev()
                .find(|&&(c, _)| c == car)
                .is_some_and(|&(_, kind)| kind != 0)
        }
        fn export_mission_car(&self, _: u64) -> bool {
            false
        }
        fn crane_message(&mut self, _: &str, _: Option<i32>) {}
        fn lift_export(&mut self, serial: u64, _: usize) -> Option<super::super::crane::Cargo> {
            if self.driving == Some(serial) {
                return None;
            }
            let index = self.made.iter().position(|c| c.handle == serial)?;
            let car = self.made.remove(index);
            Some(super::super::crane::Cargo {
                model_index: 0,
                model: car.model as u8,
                angle: 0,
                remap: 0,
                damage: 100 - car.health,
                value: 4,
            })
        }
        fn car_length(&self, car: u64) -> Option<i32> {
            self.made.iter().any(|c| c.handle == car).then_some(62)
        }
        /// He gets out, and the car stands where it is.
        fn park_walk_out(&mut self, (x, y): (i32, i32), turn: i32) -> bool {
            self.parked.push(format!("out at ({x},{y}) facing {turn}"));
            self.driving = None;
            self.in_car = None;
            true
        }
        fn car_unmark(&mut self, car: u64) {
            self.parked.push(format!("unmark {car}"));
        }
        fn car_lock(&mut self, car: u64, locked: bool) {
            self.locks.push((car, locked));
        }
        fn car_invuln(&mut self, car: u64, on: bool) {
            self.invulns.push((car, on));
        }
        fn car_hunt(&mut self, car: u64, mode: i32) {
            self.hunts.push((car, mode));
        }
        fn ped_explode(&mut self, _serial: Option<u64>) {}
        fn car_explode(&mut self, car: u64) {
            self.exploded.push(car);
        }
        fn car_remap(&mut self, car: u64, paint: i32) {
            self.repaints.push((car, paint));
        }
        fn car_setbomb(&mut self, car: u64, kind: i32) {
            self.bombs.push((car, kind));
        }
        fn bomb_message(&mut self, armed: bool) {
            self.bomb_texts.push(armed);
        }
        fn freeze_enter(&mut self, frozen: bool) {
            self.freezes.push(frozen);
        }
        fn model_start(&mut self) -> bool {
            if !self.model_ready || self.model == Some(ModelState::Alive) {
                return false;
            }
            self.model_starts += 1;
            self.model = Some(ModelState::Alive);
            true
        }
        fn model_state(&self) -> Option<ModelState> {
            self.model
        }
        fn model_return(&mut self) {
            self.model_returns += 1;
            self.model = None;
        }
        fn car_dummy_on(&mut self, car: u64) {
            self.dummied.push(car);
        }
        fn car_sendto(&mut self, car: u64, bx: i32, by: i32) {
            self.cars_sent.push((car, bx, by));
        }
        fn car_driver_in(&mut self, car: u64) {
            self.drivers_in.push(car);
        }
        fn map_type(&mut self, x: i32, y: i32, layer: i32, value: u32) {
            self.map_edits
                .push(format!("({x},{y},{layer}) type {value:#x}"));
        }
        fn map_face(&mut self, x: i32, y: i32, layer: i32, face: u8, tile: u8) {
            self.map_edits
                .push(format!("({x},{y},{layer}) face {face} tile {tile}"));
        }
        fn explode_block(&mut self, x: i32, y: i32, face: i32, debris: bool) {
            self.map_edits.push(format!(
                "({x},{y}) face {face} blast{}",
                if debris { " rubble" } else { "" }
            ));
        }
        fn car_remove(&mut self, car: u64) {
            self.parked.push(format!("remove {car}"));
        }
        fn say_voice(&mut self, line: u8) {
            self.voices.push(line);
        }
        fn kf_clock(&mut self, which: usize, frames: i32) {
            self.kf_clocks.push((which, frames));
        }
        fn stop_endless(&mut self) {
            self.endless_stopped += 1;
        }
    }

    fn vm(script: &str) -> Vm {
        let text = format!("[1]\nT, 22, nyc.cmp, 0,\n1 1\n{script}");
        let s = ppc_formats::mission::parse(text.as_bytes()).unwrap();
        Vm::new(&s[0])
    }

    /// Run game frames until `n` of them have passed.
    fn frames(vm: &mut Vm, w: &mut Fake, n: usize) {
        for _ in 0..n {
            vm.run_frame(w);
        }
    }

    /// The script's processes, past the player's own slot.
    fn jobs(vm: &Vm) -> Vec<(usize, i32, &str)> {
        let mut r = vm.running();
        r.retain(|j| j.0 >= FIRST_SCRIPT_SLOT);
        r
    }

    #[test]
    fn a_trigger_starts_its_line_in_slot_four_and_survive_lasts_p4_plus_one_frames() {
        let mut v = vm("1 1 (10,10,4) TRIGGER 100 0\n-1\n0 DONOWT 0 0 0 0 0\n\
            100 SURVIVE 0 0 0 3 250\n101 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake {
            block: Some((11, 10)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        assert!(jobs(&v).is_empty(), "radius 0 is the block itself");
        w.block = Some((10, 10));
        // Frame 1: fired, and SURVIVE loads its count; frames 2, 3, 4 count it
        // down; the fourth reaches 0, pays and moves on.
        frames(&mut v, &mut w, 3);
        assert_eq!(jobs(&v), vec![(4, 100, "SURVIVE")]);
        assert_eq!(v.cmds[1].p[2], 1, "the count is the command's own p3");
        frames(&mut v, &mut w, 1);
        assert_eq!(jobs(&v), vec![(4, 101, "DONOWT")]);
        assert_eq!(w.paid, vec![250], "SURVIVE pays p5");
        assert_eq!(v.triggers[0].state, TriggerState::Started);
    }

    #[test]
    fn ending_rearms_the_trigger_unless_disable_made_the_process_forget_it() {
        let mut v = vm(
            "1 1 (5,5,4) TRIGGER 100 1\n2 1 (50,50,4) TRIGGER 200 0\n-1\n\
            0 DONOWT 0 0 0 0 0\n100 SURVIVE 0 -1 0 0 0\n200 DISABLE 2 -1 0 0 0\n-1\n",
        );
        let mut w = Fake {
            block: Some((6, 4)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        assert!(jobs(&v).is_empty(), "SURVIVE 0 ends on its second frame");
        assert_eq!(v.triggers[0].state, TriggerState::Armed, "re-armed by -1");
        w.block = Some((50, 50));
        frames(&mut v, &mut w, 1);
        assert!(jobs(&v).is_empty());
        assert_eq!(
            v.triggers[1].state,
            TriggerState::Disabled,
            "and not re-armed"
        );
    }

    #[test]
    fn a_missing_label_lands_on_command_zero_and_an_unported_one_waits_logged() {
        let mut v = vm("1 1 (5,5,4) TRIGGER 100 0\n-1\n0 DONOWT 0 0 0 0 0\n\
            100 COMPARE 1 999 0 0 0\n-1\n");
        // The trigger's handle is 0, which equals p4: success, to label 999.
        let mut w = Fake {
            block: Some((5, 5)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 1);
        assert_eq!(
            jobs(&v),
            vec![(4, 0, "DONOWT")],
            "999 is no label: command 0"
        );

        let mut v = vm("1 1 (5,5,4) TRIGGER 100 0\n-1\n0 DONOWT 0 0 0 0 0\n\
            100 LOCATE_STOPPED 0 0 0 0 0\n-1\n");
        frames(&mut v, &mut w, 3);
        assert_eq!(jobs(&v), vec![(4, 100, "LOCATE_STOPPED")], "it waits on it");
        let log = v.drain_log();
        assert_eq!(
            log.iter().filter(|l| l.contains("waits")).count(),
            1,
            "{log:?}"
        );
    }

    #[test]
    fn crane_refusals_and_lost_cars_branch_without_paying() {
        let script = "285 1 (864,14114,192) CRANE 1 512\n286 1 (13,218,3) DUMMY 0 0\n-1\n\
            2 CRANE 285 8 9 286 10\n8 DONOWT 0 0 0 0 0\n9 DONOWT 0 0 0 0 0\n-1\n";
        for (model, moves) in [(4, false), (22, true)] {
            let mut v = vm(script);
            let mut w = Fake {
                car: Some(model),
                ..Fake::default()
            };
            w.driving = w.car_on(model.into(), [13, 218, 3], 0);
            v.run_frame(&mut w);
            if moves {
                assert_eq!(v.running()[0].1, 2);
                w.made[0].at.0 += 65 << 16;
                v.run_frame(&mut w);
            }
            assert_eq!(v.running()[0].1, 9);
            assert!(w.paid.is_empty());
            assert_eq!(w.made.len(), 1);
        }
    }

    #[test]
    fn counters_compare_and_pay_on_success() {
        let mut v = vm(
            "1 1 (5,5,4) TRIGGER 100 0\n7 (0,0,0) COUNTER 2 0\n-1\n0 DONOWT 0 0 0 0 0\n\
            100 INCCOUNT 7 0 110 3 40\n101 DECCOUNT 7 0 120 0 0\n102 COMPARE 7 0 130 2 7\n\
            103 DONOWT 0 0 0 0 0\n110 DONOWT 0 0 0 0 0\n120 DONOWT 0 0 0 0 0\n\
            130 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake {
            block: Some((5, 5)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 3);
        // 2 + 1 = 3 reaches p4: pay 40, p2; 3 - 1 = 2 > 0: p3 (120).
        assert_eq!(jobs(&v), vec![(4, 120, "DONOWT")]);
        assert_eq!(w.paid, vec![40]);
        assert_eq!(v.decls[1].handle, 2);
    }

    #[test]
    fn inc_heads_advances_and_pays_once() {
        let mut v = vm("-1\n6181 INC_HEADS 2 0 0 -1 0\n6190 ARROW_OFF 0 0 0 0 0\n\
            6200 INC_HEADS 1 30 99 -1 37\n99 DONOWT 0 -1 0 0 0\n30 DONOWT 0 -1 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (6190, "ARROW_OFF"));
        assert_eq!(w.head_increments, [2]);
        frames(&mut v, &mut w, 2);
        assert_eq!(on(&v), (30, "DONOWT"));
        frames(&mut v, &mut w, 1);
        assert_eq!(w.head_increments, [2, 1]);
        assert_eq!(w.paid, [37]);
    }

    #[test]
    fn score_gate_retries_then_drops_the_wanted_level() {
        let mut v = vm(
            "-1\n0 SCORE_CHECK 1000000 20 10 0 0\n10 SCORE_CHECK 1000000 20 10 0 0\n\
            20 DROP_WANTED_LEVEL 0 30 10 0 40\n30 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake {
            score: 999_999,
            wanted: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        assert_eq!(on(&v), (10, "SCORE_CHECK"));
        assert!(w.wanted);
        assert!(w.paid.is_empty());
        w.score += 1;
        frames(&mut v, &mut w, 2);
        assert_eq!(on(&v), (30, "DONOWT"));
        assert!(!w.wanted);
        assert_eq!(w.paid, [40]);
    }

    #[test]
    fn a_score_check_loop_then_end_completes_the_chapter_at_the_points_target() {
        // The player's own command list: the way Windy City sets its points target.
        let mut v = vm(
            "-1\n0 SCORE_CHECK 1000 10 5 0 0\n5 SCORE_CHECK 1000 10 5 0 0\n10 END 1 0 0 0 0\n-1\n",
        );
        let mut w = Fake {
            score: 999,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 3);
        assert!(!v.log.iter().any(|l| l.contains("chapter ends")));
        w.score = 1000;
        frames(&mut v, &mut w, 3);
        assert!(
            v.log
                .iter()
                .any(|l| l == "mission: the chapter ends with result 1")
        );
    }

    #[test]
    fn wreck_uses_the_recorded_train_after_the_player_leaves() {
        let mut v = vm(
            "506 (0,0,0) DUMMY 0 0\n-1\n0 IS_PLAYER_ON_TRAIN 506 20 10 0 0\n\
            10 IS_PLAYER_ON_TRAIN 506 20 10 0 25\n20 WRECK_A_TRAIN 506 30 -1 -1 50000\n\
            30 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (10, "IS_PLAYER_ON_TRAIN"));
        w.train = Some(1);
        frames(&mut v, &mut w, 1);
        w.train = None;
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (30, "DONOWT"));
        assert_eq!(w.wrecks, [1]);
        assert_eq!(w.paid, [25, 50000]);
    }

    #[test]
    fn kickstart_records_its_child_and_kill_side_proc_ends_it() {
        let mut v = vm("1 1 (5,5,4) TRIGGER 100 0\n-1\n0 DONOWT 0 0 0 0 0\n\
            100 KICKSTART 0 102 0 -1 0\n101 DONOWT 0 0 0 0 0\n102 SURVIVE 0 0 0 2 0\n\
            103 KILL_SIDE_PROC 100 0 0 0 0\n104 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake {
            block: Some((5, 5)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 1);
        // p1 0: the child starts at the next command (101) in slot 5, and runs
        // in this frame because its slot comes later.
        assert_eq!(jobs(&v), vec![(4, 102, "SURVIVE"), (5, 101, "DONOWT")]);
        assert_eq!(
            v.procs[5].parent, 0,
            "the child's parent is the root player"
        );
        assert_eq!((v.cmds[1].p[3], v.cmds[1].p[4]), (0, 4), "record 0, slot 4");
        frames(&mut v, &mut w, 4);
        assert_eq!(jobs(&v), vec![(4, 104, "DONOWT")], "the child is gone");
    }

    #[test]
    fn next_kick_siblings_can_be_selected_individually() {
        for selector in 1..=4 {
            let mut v = vm(&format!(
                "-1\n0 KICKSTART 100 10 0 -1 -1\n\
                10 NEXT_KICK 0 20 -1 0 256\n110 SURVIVE 0 -1 0 20 2\n\
                20 NEXT_KICK 120 0 -1 0 0\n30 NEXT_KICK 130 40 -1 0 0\n\
                40 KILL_SPEC_PROC 0 50 0 {selector} 0\n50 DONOWT 0 0 0 0 0\n\
                100 SURVIVE 0 -1 0 20 1\n120 SURVIVE 0 -1 0 20 4\n\
                130 SURVIVE 0 -1 0 20 8\n-1\n"
            ));
            let mut w = Fake::default();
            frames(&mut v, &mut w, 30);
            assert_eq!(w.paid.iter().sum::<i32>(), 15 - (1 << (selector - 1)));
            assert_eq!(on(&v), (50, "DONOWT"));
        }
    }

    #[test]
    fn set_killtrig_replaces_the_link_and_only_the_selected_child_loses_its_payout() {
        for (selector, expected) in [(1, 14), (2, 13), (3, 11), (4, 7), (5, 15)] {
            let mut v = vm(&format!(
                "20 (5,5,4) TRIGGER 300 0\n-1\n\
                0 KICKSTART 100 0 0 -1 -1\n1 NEXT_KICK 110 0 0 0 0\n\
                2 NEXT_KICK 120 0 0 0 0\n3 NEXT_KICK 130 0 0 0 0\n\
                4 SET_KILLTRIG 20 0 0 0 1\n5 SET_KILLTRIG 20 7 0 0 {selector}\n\
                6 ARROW_OFF 0 -1 0 0 500\n7 DONOWT 0 0 0 0 0\n\
                100 SURVIVE 0 -1 0 20 1\n110 SURVIVE 0 -1 0 20 2\n\
                120 SURVIVE 0 -1 0 20 4\n130 SURVIVE 0 -1 0 20 8\n\
                300 DISABLE 20 -1 0 0 100\n-1\n"
            ));
            let mut w = Fake::default();
            frames(&mut v, &mut w, 6);
            assert_eq!(on(&v), (7, "DONOWT"));
            assert_eq!(jobs(&v).len(), 4);
            assert!(w.paid.is_empty());
            w.block = Some((5, 5));
            frames(&mut v, &mut w, 25);
            assert_eq!(w.paid.iter().sum::<i32>(), 100 + expected);
        }
    }

    #[test]
    fn set_killtrig_keeps_the_slot_after_its_kick_entry_is_cleared_and_reused() {
        let mut v = vm("20 (5,5,4) TRIGGER 300 0\n-1\n\
            0 KICKSTART 100 0 0 -1 -1\n1 SET_KILLTRIG 20 0 0 0 1\n\
            2 KILL_SPEC_PROC 0 0 0 1 0\n3 NEXT_KICK 200 0 0 0 0\n\
            4 DONOWT 0 0 0 0 0\n100 DONOWT 0 0 0 0 0\n\
            200 DONOWT 0 0 0 0 0\n300 DISABLE 20 -1 0 0 100\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 4);
        assert_eq!(jobs(&v), [(4, 200, "DONOWT")]);
        w.block = Some((5, 5));
        frames(&mut v, &mut w, 1);
        assert!(jobs(&v).is_empty());
        assert_eq!(w.paid, [100]);
    }

    #[test]
    fn set_killtrig_before_the_launcher_runs_selects_the_player_process() {
        let mut v = vm("8 (40,40,4) TRIGGER 300 0\n20 (5,5,4) TRIGGER 300 0\n-1\n\
            0 SET_KILLTRIG 20 0 0 10 1\n10 KICKSTART 100 0 0 -1 -1\n\
            11 SURVIVE 0 -1 0 10 500\n100 SURVIVE 0 -1 0 10 1000\n\
            300 DISABLE 20 -1 0 0 100\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        w.block = Some((5, 5));
        frames(&mut v, &mut w, 15);
        assert_eq!(w.paid, [100, 1000]);
    }

    #[test]
    fn set_killtrig_on_a_damage_trigger_spares_the_child_only_for_alt_damage() {
        for (kind, survives) in [("DAMAGE_TRIG", false), ("ALT_DAMAGE_TRIG", true)] {
            let mut v = vm(&format!(
                "160 (5,5,4) {kind} 300 1\n-1\n\
                0 KICKSTART 100 0 0 -1 -1\n1 SET_KILLTRIG 160 0 0 0 1\n\
                2 ENABLE 160 0 0 0 0\n3 DONOWT 0 0 0 0 0\n\
                100 DONOWT 0 0 0 0 0\n300 DISABLE 160 -1 0 0 100\n-1\n"
            ));
            let mut w = Fake {
                block: Some((5, 5)),
                driving: Some(9),
                made: vec![FakeCar {
                    handle: 9,
                    model: 47,
                    block: [5, 5, 4],
                    turn: 0,
                    at: (5 << 22, 5 << 22),
                    health: 100,
                }],
                ..Fake::default()
            };
            frames(&mut v, &mut w, 4);
            w.made[0].health = 0;
            frames(&mut v, &mut w, 1);
            assert_eq!(w.paid, [100]);
            assert_eq!(v.procs[4].in_use, survives);
        }
    }

    #[test]
    fn next_kick_reuses_cleared_entries_and_runs_unrecorded_when_full() {
        let mut v = vm("-1\n0 KICKSTART 100 0 0 -1 -1\n1 NEXT_KICK 101 0 0 0 0\n\
            2 KILL_SPEC_PROC 0 0 0 1 0\n3 NEXT_KICK 102 0 0 0 0\n\
            4 NEXT_KICK 103 0 0 0 0\n5 NEXT_KICK 104 0 0 0 0\n\
            6 NEXT_KICK 105 0 0 0 0\n7 KILL_SPEC_PROC 0 0 0 1 0\n\
            8 KILL_PROCESS 0 0 0 0 0\n9 DONOWT 0 0 0 0 0\n\
            100 DONOWT 0 0 0 0 0\n101 DONOWT 0 0 0 0 0\n102 DONOWT 0 0 0 0 0\n\
            103 DONOWT 0 0 0 0 0\n104 DONOWT 0 0 0 0 0\n105 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 8);
        assert_eq!(
            jobs(&v),
            [
                (5, 101, "DONOWT"),
                (6, 103, "DONOWT"),
                (7, 104, "DONOWT"),
                (8, 105, "DONOWT")
            ]
        );
        frames(&mut v, &mut w, 1);
        assert_eq!(jobs(&v), [(8, 105, "DONOWT")]);
    }

    #[test]
    fn next_kick_without_a_record_inherits_the_callers_job_and_keep_class() {
        let mut v = vm("-1\n0 KICKSTART 10 1 0 -1 -1\n1 DONOWT 0 0 0 0 0\n\
            10 KEEP_THIS_PROC 0 11 0 0 0\n11 NEXT_KICK 30 -1 0 20 0\n\
            20 KICKSTART 30 0 0 -1 -1\n30 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        v.jobs |= 1 << 4;
        frames(&mut v, &mut w, 1);
        assert_eq!(jobs(&v), [(5, 30, "DONOWT")]);
        assert_eq!((v.procs[5].parent, v.procs[5].keep), (PLAYER_SLOT, 1));
        assert!(v.mission_active());
        assert!(v.kick_record(20).is_none());
    }

    #[test]
    fn kill_process_ends_the_watchers_and_leaves_the_failure_sequence_running() {
        // Restaurant failure sequence: watcher 403 starts 452, then cancels 327.
        let mut v = vm("-1\n0 KICKSTART 327 1 0 -1 -1\n1 DONOWT 0 0 0 0 0\n\
            327 KICKSTART 403 329 0 -1 -1\n329 NEXT_KICK 400 328 -1 327 -1\n328 DONOWT 0 0 0 0 0\n\
            403 KICKSTART 452 405 0 -1 -1\n405 KILL_PROCESS 327 -1 -1 -1 100\n\
            452 DONOWT 0 0 0 0 0\n400 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert_eq!(jobs(&v), [(4, 328, "DONOWT"), (6, 452, "DONOWT")]);
        assert_eq!(w.paid, [100]);
    }

    #[test]
    fn kill_process_hits_a_reused_slot_once_then_pays_and_advances_again() {
        let mut v = vm("-1\n0 KICKSTART 100 1 0 -1 -1\n1 KICKSTART 200 2 0 -1 -1\n\
            2 KILL_PROCESS 0 4 -1 0 10\n3 DONOWT 0 0 0 0 0\n\
            4 KICKSTART 300 5 0 -1 -1\n5 KILL_PROCESS 0 0 -1 0 20\n\
            6 DONOWT 0 0 0 0 0\n100 ARROW_OFF 0 -1 0 0 0\n\
            200 DONOWT 0 0 0 0 0\n300 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert_eq!(jobs(&v), [(4, 200, "DONOWT")]);
        frames(&mut v, &mut w, 1);
        assert!(jobs(&v).is_empty());
        frames(&mut v, &mut w, 2);
        assert_eq!(jobs(&v), [(4, 300, "DONOWT")]);
        assert_eq!(on(&v), (6, "DONOWT"));
        assert_eq!(w.paid, [10, 20]);
    }

    #[test]
    fn kill_process_waits_on_a_kickstart_that_never_ran() {
        let mut v = vm("-1\n0 KILL_PROCESS 10 1 -1 0 100\n1 DONOWT 0 0 0 0 0\n\
            10 KICKSTART 1 -1 0 -1 -1\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert_eq!(on(&v), (0, "KILL_PROCESS"));
        assert!(w.paid.is_empty());
    }

    #[test]
    fn kill_spec_proc_self_target_pays_and_only_selector_one_ends_the_child() {
        for selector in [-1, 0, 1, 2, 3, 4] {
            let mut v = vm(&format!(
                "-1\n1333 KICKSTART 1361 1500 0 0 0\n\
                1361 KILL_SPEC_PROC 1333 1362 1399 {selector} 100\n\
                1362 DONOWT 0 0 0 0 0\n1399 DONOWT 0 0 0 0 0\n1500 DONOWT 0 0 0 0 0\n-1\n"
            ));
            let mut w = Fake::default();
            frames(&mut v, &mut w, 2);
            assert_eq!(on(&v), (1500, "DONOWT"));
            if selector == 1 {
                assert!(jobs(&v).is_empty());
            } else {
                assert_eq!(jobs(&v), [(4, 1362, "DONOWT")]);
            }
            assert_eq!(w.paid, [100]);
        }
    }

    #[test]
    fn kill_spec_proc_spares_cleared_entries_and_targets_reused_slots() {
        let mut v = vm("-1\n0 KICKSTART 100 1 0 0 0\n1 KICKSTART 101 2 0 0 0\n\
            2 KILL_SPEC_PROC 90 3 -1 1 10\n3 KILL_SPEC_PROC 0 4 -1 1 20\n\
            4 KICKSTART 102 5 0 -1 0\n5 KILL_SPEC_PROC 0 6 -1 1 30\n\
            6 KILL_SPEC_PROC 4 7 -1 1 40\n7 KICKSTART 103 8 0 -1 0\n\
            8 KICKSTART 100 9 0 -1 0\n9 KILL_SPEC_PROC 7 10 -1 1 50\n10 DONOWT 0 0 0 0 0\n\
            90 KICKSTART 100 0 0 0 0\n100 DONOWT 0 0 0 0 0\n101 DONOWT 0 0 0 0 0\n\
            102 DONOWT 0 0 0 0 0\n103 ARROW_OFF 0 -1 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        assert_eq!(jobs(&v), [(4, 100, "DONOWT"), (5, 101, "DONOWT")]);
        frames(&mut v, &mut w, 3);
        assert_eq!(jobs(&v), [(4, 102, "DONOWT"), (5, 101, "DONOWT")]);
        frames(&mut v, &mut w, 4);
        assert_eq!(on(&v), (10, "DONOWT"));
        assert_eq!(jobs(&v), [(5, 101, "DONOWT")]);
        assert_eq!(w.paid, [10, 20, 30, 40, 50]);
    }

    #[test]
    fn startup_runs_once_and_the_target_ends_everything() {
        let mut v = vm("1 1 (5,5,4) TRIGGER 100 0\n2 1 (9,9,4) TRIGGER 100 0\n-1\n\
            0 DONOWT 0 0 0 0 0\n100 STARTUP 1 0 0 0 0\n101 MOBILE_BRIEF 0 0 0 0 1001\n\
            102 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake {
            block: Some((5, 5)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        assert_eq!(
            v.drain_briefs(),
            vec![Brief::Box {
                icon: BriefKind::Mobile,
                key: 1001
            }]
        );
        w.block = Some((9, 9));
        frames(&mut v, &mut w, 2);
        assert_eq!(jobs(&v), vec![(4, 102, "DONOWT"), (5, 100, "STARTUP")]);
        w.target = true;
        frames(&mut v, &mut w, 1);
        assert!(v.running().is_empty(), "the player's slot too");
    }
    #[test]
    fn the_players_slot_runs_from_command_zero() {
        // As in the probe arena (`weapons_ammo`): nothing triggers these.
        let mut v = vm(
            "3 (126,128,4) POWERUP 2 20\n4 (125,128,4) POWERUP 4 10\n-1\n\
            0 POWERUP_ON 3 0 0 0 0\n1 POWERUP_ON 4 0 0 0 0\n2 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake::default();
        assert_eq!(v.running(), vec![(0, 0, "POWERUP_ON")]);
        assert_eq!((v.procs[0].trigger, v.procs[0].parent), (0, -1));
        frames(&mut v, &mut w, 2);
        assert_eq!(v.running(), vec![(0, 2, "DONOWT")]);
        assert_eq!(
            w.crates,
            vec![([126, 128, 4], 2, 20), ([125, 128, 4], 4, 10)]
        );
        assert!(w.paid.is_empty(), "POWERUP_ON does not pay");
    }

    #[test]
    fn powerup_off_takes_the_crate_away_and_pays() {
        let mut v = vm("3 (126,128,4) POWERUP 15 1\n-1\n0 POWERUP_ON 3 0 0 0 0\n\
            1 POWERUP_OFF 3 0 0 0 500\n2 POWERUP_OFF 3 0 0 0 500\n3 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert!(w.crates.is_empty());
        frames(&mut v, &mut w, 1);
        assert_eq!(
            w.paid,
            vec![500, 500],
            "it pays whether or not one was there"
        );
        assert_eq!(v.running(), vec![(0, 3, "DONOWT")]);
    }

    #[test]
    fn is_powerup_done_waits_p4_frames_or_none() {
        let script = |p4: i32| {
            format!(
                "3 (126,128,4) POWERUP 2 20\n-1\n0 POWERUP_ON 3 0 0 0 0\n\
                 1 IS_POWERUP_DONE 3 10 20 {p4} 90\n2 DONOWT 0 0 0 0 0\n\
                 10 DONOWT 0 0 0 0 0\n20 DONOWT 0 0 0 0 0\n-1\n"
            )
        };
        // Still there: p3 on the third frame on it.
        let mut v = vm(&script(3));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        assert_eq!(v.running(), vec![(0, 1, "IS_POWERUP_DONE")]);
        frames(&mut v, &mut w, 1);
        assert_eq!(v.running(), vec![(0, 20, "DONOWT")]);
        assert!(w.paid.is_empty());

        // With p4 0 it looks once.
        let mut v = vm(&script(0));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert_eq!(v.running(), vec![(0, 20, "DONOWT")]);

        // Taken while it waits: pay p5 and take p2.
        let mut v = vm(&script(3));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        w.crates.clear();
        frames(&mut v, &mut w, 1);
        assert_eq!(v.running(), vec![(0, 10, "DONOWT")]);
        assert_eq!(w.paid, vec![90]);
    }

    #[test]
    fn a_kind_15_crate_left_alone_speaks_line_12_and_others_do_not() {
        let script = |kind: i32| {
            format!(
                "3 (126,128,4) POWERUP {kind} 1\n-1\n0 POWERUP_ON 3 0 0 0 0\n\
                 1 IS_POWERUP_DONE 3 10 20 0 90\n10 DONOWT 0 0 0 0 0\n\
                 20 DONOWT 0 0 0 0 0\n-1\n"
            )
        };
        let mut v = vm(&script(15));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert_eq!(v.running(), vec![(0, 20, "DONOWT")]);
        assert_eq!(w.voices, vec![crate::audio::voice::BUSTED_WASTED]);

        let mut v = vm(&script(13));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert_eq!(v.running(), vec![(0, 20, "DONOWT")]);
        assert!(w.voices.is_empty(), "only kind 15 speaks");

        // Taken: p2, and nothing said.
        let mut v = vm(&script(15));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        w.crates.clear();
        frames(&mut v, &mut w, 1);
        assert_eq!(v.running(), vec![(0, 10, "DONOWT")]);
        assert!(w.voices.is_empty());
    }

    #[test]
    fn startup_speaks_line_0_ten_frames_later() {
        let mut v = vm("1 1 (5,5,4) TRIGGER 100 0\n-1\n0 DONOWT 0 0 0 0 0\n\
            100 STARTUP 1 0 0 0 0\n101 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake {
            block: Some((5, 5)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        assert!(w.voices.is_empty(), "queued, not yet due");
        frames(&mut v, &mut w, 12);
        assert_eq!(w.voices, vec![crate::audio::voice::STARTUP]);
        frames(&mut v, &mut w, 20);
        assert_eq!(w.voices.len(), 1, "once");
    }

    #[test]
    fn enable_switches_on_a_door_and_rearms_a_watch_trigger_independently() {
        let mut v = vm(
            "5 (10,10,3) DOOR 0 11 7\n232 (183,35,4) DUM_MISSION_TRIG 1065 3 230\n\
            6 (20,20,3) MODEL_BARRIER 0 8 4 18\n-1\n\
            0 DISABLE 232 1 0 0 0\n1 ENABLE 5 3 -1 0 30\n\
            3 ENABLE 6 1063 -1 0 0\n1063 ENABLE 232 0 -1 0 0\n1064 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert!(v.doors[0].on);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        assert_eq!(on(&v), (3, "ENABLE"));
        assert_eq!(w.paid, [30]);
        frames(&mut v, &mut w, 2);
        assert!(!v.doors[1].on);
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        assert_eq!(on(&v), (1064, "DONOWT"));
    }

    #[test]
    fn door_on_turns_the_door_on_and_reset_puts_out_what_has_no_flag() {
        let mut v = vm("5 1 (10,10,3) DOOR 0 11 7\n6 (20,20,3) DOOR 0 11 7\n\
            7 (5,5,4) TRIGGER 100 0\n8 1 (6,6,4) TRIGGER 100 0\n9 (30,30,3) BARRIER 0 0\n-1\n\
            0 DOOR_ON 5 0 0 0 30\n1 DOOR_ON 6 0 0 0 0\n2 RESET 0 0 0 0 0\n\
            3 DOOR_ON 9 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        assert_eq!(v.doors.len(), 3);
        assert!(v.doors.iter().all(|d| d.state == DoorState::Shut && !d.on));
        frames(&mut v, &mut w, 2);
        assert!(v.doors[0].on && v.doors[1].on);
        assert_eq!(w.paid, vec![30], "DOOR_ON pays p5");
        frames(&mut v, &mut w, 1);
        assert!(v.doors[0].on, "a door with its flag stays on");
        assert!(!v.doors[1].on, "one without is turned off");
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        assert_eq!(v.triggers[1].state, TriggerState::Armed);
        frames(&mut v, &mut w, 2);
        assert!(v.doors[2].on);
    }

    #[test]
    fn door_on_opens_barriers_only_for_matching_vehicles_in_range() {
        for (gate, model) in [
            ("BASIC_BARRIER 0 4 8", 18),
            ("BARRIER 0 4 8", 44),
            ("MODEL_BARRIER 0 8 4 18", 18),
        ] {
            let mut v = vm(&format!(
                "5 (10,10,3) {gate}\n-1\n0 DOOR_ON 5 2 0 0 30\n2 DONOWT 0 0 0 0 0\n-1\n"
            ));
            let mut w = Fake::default();
            frames(&mut v, &mut w, 1);
            assert!(v.doors[0].on);
            assert_eq!(on(&v), (2, "DONOWT"));
            assert_eq!(w.paid, [30]);
            if !gate.starts_with("BASIC_BARRIER") {
                w.car = Some(7);
            }
            v.door_pass(&mut w, (11, 11));
            assert_eq!(v.doors[0].state, DoorState::Shut);
            w.car = Some(model);
            v.door_pass(&mut w, (12, 11));
            assert_eq!(v.doors[0].state, DoorState::Shut);
            v.door_pass(&mut w, (11, 11));
            assert_eq!(v.doors[0].state, DoorState::Opening);
        }
    }

    #[test]
    fn door_on_advances_past_a_dummy_and_branches_on_an_absent_label() {
        let mut v = vm("154 (4,4,3) BARRIER 0 4 8\n158 (0,0,0) DUMMY 0 0\n-1\n\
            0 DOOR_ON 158 1 3 0 30\n1 DOOR_ON 999 2 3 0 40\n\
            2 END 0 0 0 0 0\n3 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert_eq!(on(&v), (3, "DONOWT"));
        assert_eq!(w.paid, [30]);
        assert!(!v.doors[0].on);
    }

    #[test]
    fn specific_gates_check_the_named_car_and_its_current_paint() {
        for (gate, radius) in [("SPECIFIC_DOOR", 3), ("SPECIFIC_BARR", 2)] {
            let mut v = vm(&format!(
                "5 (10,10,3) {gate} 2 4 8 6 3\n6 (4,4,3) FUTURECAR 18 0\n-1\n\
                 0 PARKED_ON 6 0 0 0 0\n1 DOOR_ON 5 0 0 0 0\n2 DONOWT 0 0 0 0 0\n-1\n"
            ));
            let mut w = Fake::default();
            frames(&mut v, &mut w, 2);
            w.car = Some(18);
            w.colour = Some(3);
            w.driving = Some(w.made[0].handle + 1);
            v.door_pass(&mut w, (10, 10));
            assert_eq!(v.doors[0].state, DoorState::Shut);
            w.driving = Some(w.made[0].handle);
            w.colour = Some(2);
            v.door_pass(&mut w, (10, 10));
            assert_eq!(v.doors[0].state, DoorState::Shut);
            w.colour = Some(3);
            v.door_pass(&mut w, (11 + radius, 10));
            assert_eq!(v.doors[0].state, DoorState::Shut);
            v.door_pass(&mut w, (10 + radius, 10));
            assert_eq!(v.doors[0].state, DoorState::Opening);
        }
    }

    #[test]
    fn door_off_disables_specific_doors_and_barriers_without_closing_them() {
        for kind in ["SPECIFIC_DOOR", "MODEL_BARRIER", "SPECIFIC_BARR"] {
            let mut v = vm(&format!(
                "5 (10,10,3) DOOR 0 11 7\n6 (20,20,3) {kind} 2 4 8 5 -1\n-1\n\
                0 DOOR_OFF 6 2 -1 0 30\n1 END 0 0 0 0 0\n2 DONOWT 0 0 0 0 0\n-1\n"
            ));
            let mut w = Fake::default();
            v.doors[0].on = true;
            v.doors[1].on = true;
            v.doors[1].state = DoorState::Open;
            frames(&mut v, &mut w, 1);
            assert!(v.doors[0].on);
            assert!(!v.doors[1].on);
            assert_eq!(v.doors[1].state, DoorState::Open);
            assert_eq!(w.paid, vec![30]);
            assert_eq!(on(&v), (2, "DONOWT"));
        }
    }

    #[test]
    fn door_off_waits_while_the_door_moves() {
        let mut v = vm("5 1 (10,10,3) DOOR 0 11 7\n-1\n\
            0 DOOR_OFF 5 0 0 0 0\n1 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        v.doors[0].state = DoorState::Closing;
        v.doors[0].on = true;
        frames(&mut v, &mut w, 3);
        assert_eq!(v.running(), vec![(0, 0, "DOOR_OFF")]);
        v.doors[0].state = DoorState::Open;
        frames(&mut v, &mut w, 1);
        assert_eq!(v.running(), vec![(0, 1, "DONOWT")]);
        assert!(!v.doors[0].on);
    }

    /// Two phones on (50,50) and (51,50), their MPHONES trigger (radius 3)
    /// and its PHONE_TOGG (radius 5); a side process from a TRIGGER.
    const PHONES: &str = "10 1 (50,50,4) TELEPHONE 0 0\n11 1 (51,50,4) TELEPHONE 0 256\n\
        20 1 (50,50,4) MPHONES 100 3\n21 1 (50,50,4) PHONE_TOGG 20 5\n\
        22 1 (53,50,4) TRIGGER 200 0\n-1\n\
        0 DONOWT 0 0 0 0 0\n100 MPHONE 10 0 2 30 100\n101 SURVIVE 0 0 0 1000 0\n\
        102 SURVIVE 0 0 0 1000 0\n200 DONOWT 0 0 0 0 0\n-1\n";

    #[test]
    fn the_phone_rings_and_answering_takes_that_phones_line() {
        let mut v = vm(PHONES);
        assert_eq!(
            v.decls[1].second, -1,
            "a TELEPHONE's first number, if above 0"
        );
        assert_eq!(v.triggers[1].line, 0, "the PHONE_TOGG names trigger 0");
        let mut w = Fake {
            block: Some((53, 50)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 1);
        assert_eq!(jobs(&v), vec![(4, 100, "MPHONE"), (5, 200, "DONOWT")]);
        assert!(v.ringing);
        assert_eq!(v.triggers[0].state, TriggerState::Started);
        // He walks onto the second phone, within 16 pixels of its centre.
        w.at = Some((51 * 64 + 32 + 15, 50 * 64 + 32 - 15));
        frames(&mut v, &mut w, 1);
        assert_eq!(jobs(&v), vec![(4, 102, "SURVIVE")], "its line; 200 ended");
        assert_eq!(
            v.triggers[2].state,
            TriggerState::Armed,
            "re-armed by the end"
        );
        assert!(!v.ringing && v.phone_lock);
        assert_eq!(v.decls[1].handle, -1, "that phone rings no more");
        assert!(w.paid.is_empty(), "MPHONE never pays");
        // The lock lasts 250 frames.
        frames(&mut v, &mut w, 250);
        assert!(v.phone_lock);
        frames(&mut v, &mut w, 1);
        assert!(!v.phone_lock);
    }

    #[test]
    fn mphone_skips_gaps_and_cleans_up_on_the_selected_handler() {
        let mut v = vm("10 (50,50,4) COUNTER 0 0\n12 1 (50,50,4) TELEPHONE 0 0\n\
            5 (10,10,4) PARKED 18 0\n-1\n0 MPHONE 10 20 3 0 40\n\
            20 DONOWT 0 0 0 0 0\n21 DONOWT 0 0 0 0 0\n22 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake {
            block: Some((50, 50)),
            ..Fake::default()
        };
        v.place_parked(&mut w);
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (22, "DONOWT"));
        assert_eq!(w.parked, ["unmark 7000"]);
        assert_eq!(v.drain_briefs(), [Brief::Clear]);
        assert!(w.paid.is_empty());
    }

    #[test]
    fn reset_with_briefs_clears_the_previous_messages_before_the_failure_card() {
        // Both section 102 failure handlers fall through to MESSAGE_BRIEF 2501.
        for label in [17774, 17792] {
            let mut v = vm(&format!(
                "-1\n0 P_BRIEF 0 {label} 0 0 1002\n{label} RESET_WITH_BRIEFS 0 0 -1 0 0\n\
                 {} MESSAGE_BRIEF 0 0 -1 0 2501\n{} SURVIVE 0 0 0 100 0\n-1\n",
                label + 1,
                label + 2
            ));
            let mut w = Fake::default();
            frames(&mut v, &mut w, 3);
            assert_eq!(
                v.drain_briefs(),
                [
                    Brief::Pager {
                        key: 1002,
                        secs: None
                    },
                    Brief::Clear,
                    Brief::Big { key: 2501 }
                ]
            );
            assert_eq!(on(&v), (label + 2, "SURVIVE"));
            assert!(w.paid.is_empty());
        }
    }

    #[test]
    fn reset_with_briefs_stops_the_alarm_pays_once_and_takes_p2() {
        let mut v = vm("241 (128,141,3) DUMMY 0 0\n-1\n\
            0 BANK_ALARM_ON 0 0 0 241 0\n1 RESET_WITH_BRIEFS 0 3 -1 0 37\n\
            2 DONOWT 0 -1 0 0 500\n3 SURVIVE 0 -1 0 30 100\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert!(v.bank_alarms[0].is_some());
        frames(&mut v, &mut w, 1);
        assert!(v.bank_alarms.iter().all(Option::is_none));
        assert_eq!(w.paid, [37]);
        assert_eq!(on(&v), (3, "SURVIVE"));
    }

    #[test]
    fn reset_removes_temporary_phone_objects_and_preserves_permanent_handles() {
        let mut v = vm(
            "10 (50,50,4) TELEPHONE 0 0\n11 1 (51,50,4) TELEPHONE 0 0\n-1\n\
            0 RESET 0 0 0 0 0\n1 MPHONE 10 20 2 0 0\n\
            20 DONOWT 0 0 0 0 0\n21 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake {
            block: Some((51, 50)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        assert_eq!(v.phones.len(), 1);
        assert_eq!(v.phones[0].block, [51, 50, 4]);
        assert_eq!(on(&v), (21, "DONOWT"));
    }

    #[test]
    fn mphone_with_no_phones_ends_without_claiming_the_ring() {
        let mut v = vm("10 (50,50,4) COUNTER 0 0\n-1\n0 MPHONE 10 0 2 0 40\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert!(v.running().is_empty());
        assert!(!v.ringing && !v.phone_lock);
        assert!(w.paid.is_empty());
    }

    #[test]
    fn available_phone_banks_tracks_enabled_and_unanswered_phones() {
        let mut v = vm("10 1 (50,50,4) TELEPHONE 0 0\n\
             11 1 (51,50,4) TELEPHONE 0 256\n\
             12 1 (80,90,4) TELEPHONE 0 0\n\
             20 1 (50,50,4) MPHONES 100 3\n\
             21 1 (80,90,4) MPHONES 110 3\n\
             -1\n\
             0 DONOWT 0 0 0 0 0\n\
             100 MPHONE 10 0 2 30 0\n\
             110 MPHONE 12 0 1 30 0\n\
             -1\n");
        assert_eq!(
            v.available_phone_banks(),
            vec![
                PhoneBank {
                    block: [50, 50],
                    remaining: 2,
                },
                PhoneBank {
                    block: [80, 90],
                    remaining: 1,
                },
            ]
        );

        v.triggers[1].state = TriggerState::Disabled;
        assert_eq!(
            v.available_phone_banks(),
            vec![PhoneBank {
                block: [50, 50],
                remaining: 2,
            }]
        );

        v.decls[0].handle = -1;
        assert_eq!(
            v.available_phone_banks(),
            vec![PhoneBank {
                block: [50, 50],
                remaining: 1,
            }]
        );

        v.decls[1].handle = -1;
        assert!(v.available_phone_banks().is_empty());
    }

    #[test]
    fn reset_releases_each_temporary_car_once_and_allows_another_job_to_spawn_it() {
        let mut v = vm(
            "5 1 (12,10,4) PARKED 31 0\n6 (10,10,4) FUTURECAR 18 256\n-1\n\
            0 PARKED_ON 6 0 0 0 0\n1 RESET 0 0 0 0 10\n2 RESET 0 0 0 0 0\n\
            3 PARKED_ON 6 0 0 0 0\n4 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake::default();
        v.place_parked(&mut w);
        frames(&mut v, &mut w, 4);
        assert_eq!(on(&v), (4, "DONOWT"));
        assert_eq!(w.parked, ["unmark 7001"]);
        assert_eq!(v.bound_car(0), Some(0));
        assert_eq!(v.bound_car(1), Some(2));
        assert_eq!((w.made[2].model, w.made[2].turn), (18, 256));
        assert_eq!(w.paid, [10]);
        assert!(v.drain_briefs().is_empty());
    }

    #[test]
    fn the_phone_rings_twice_every_36_frames_and_stops_out_of_reach() {
        let mut v = vm(PHONES);
        let mut w = Fake {
            block: Some((50, 53)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 25);
        assert_eq!(v.cmds[1].p[3], -1, "the first ring, at 0");
        assert_eq!(w.phone_rings, vec![[50, 50, 4]]);
        frames(&mut v, &mut w, 9);
        assert_eq!(v.cmds[1].p[3], 25, "the second, at -10");
        assert_eq!(w.phone_rings, vec![[50, 50, 4], [50, 50, 4]]);
        w.block = Some((66, 50));
        frames(&mut v, &mut w, 1);
        assert!(jobs(&v).iter().all(|j| j.2 != "MPHONE"), "the slot is free");
        assert!(!v.ringing);
        assert_eq!(
            v.triggers[0].state,
            TriggerState::Started,
            "and its trigger is not re-armed"
        );
        // The PHONE_TOGG re-arms it between 3 and 5 blocks out.
        w.block = Some((54, 50));
        frames(&mut v, &mut w, 1);
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
    }

    #[test]
    fn mphones_waits_out_the_lock_and_a_driver_of_model_47() {
        let mut v = vm(PHONES);
        // Near the phones, but not on one.
        let mut w = Fake {
            block: Some((50, 52)),
            car: Some(47),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        assert!(jobs(&v).iter().all(|j| j.1 != 100));
        w.car = None;
        v.phone_lock = true;
        frames(&mut v, &mut w, 1);
        assert_eq!(v.triggers[0].state, TriggerState::Firing, "it waits firing");
        frames(&mut v, &mut w, 1);
        assert_eq!(v.triggers[0].state, TriggerState::Armed, "put back");
        v.phone_lock = false;
        frames(&mut v, &mut w, 1);
        assert_eq!(v.triggers[0].state, TriggerState::Started);
        assert!(jobs(&v).iter().any(|j| j.1 == 100));
    }

    #[test]
    fn locate_section_102_waits_for_the_player_to_get_out_at_target_122() {
        let mut v = vm("122 (9670,7075,256) FUTURE 41 768\n-1\n\
            333 LOCATE 122 0 0 0 16\n334 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake {
            at: Some((9670, 7075)),
            car: Some(7),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 50);
        assert_eq!(on(&v), (333, "LOCATE"));
        w.car = None;
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (334, "DONOWT"));
        assert!(w.paid.is_empty());
    }

    #[test]
    fn locate_uses_a_strict_square_in_original_pixels_around_the_target() {
        // The DUMMY's block (10, 20) resolves to the corner (640, 1280).
        for (p5, dx, dy, reached) in [
            (0, -15, 15, true),
            (0, 16, 0, false),
            (16, 0, -16, false),
            (32, 31, -31, true),
            (32, 0, 32, false),
            (1, 1, 0, false),
            (1, 0, 0, true),
            (-1, 0, 0, false),
        ] {
            let mut v = vm(&format!(
                "3 (10,20,4) DUMMY 0 0\n-1\n\
                1 LOCATE 3 8 9 2 {p5}\n8 DONOWT 0 0 0 0 0\n9 DONOWT 0 0 0 0 0\n-1\n"
            ));
            let mut w = Fake {
                at: Some((640 + dx, 1280 + dy)),
                ..Fake::default()
            };
            frames(&mut v, &mut w, 1);
            assert_eq!(on(&v).0, if reached { 8 } else { 1 });
            frames(&mut v, &mut w, 1);
            assert_eq!(on(&v).0, if reached { 8 } else { 9 });
            assert!(w.paid.is_empty());
        }
    }

    #[test]
    fn locate_rechecks_a_live_target_before_taking_the_timeout_branch() {
        let mut v = vm("3 (100,100,4) FUTURECAR 18 0\n-1\n\
            1 PARKED_ON 3 0 0 0 0\n2 LOCATE 3 8 -1 2 1\n8 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake {
            at: Some((672, 672)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        assert_eq!(on(&v), (2, "LOCATE"));
        w.made[0].at = (672 << 16, 672 << 16);
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (8, "DONOWT"));
        assert!(w.paid.is_empty());
    }

    #[test]
    fn goto_waits_outside_either_edge_and_pays_once_on_arrival() {
        let mut v = vm("3 (191,255,320) FUTUREPED 0 0\n-1\n\
            1 GOTO 3 8 -1 0 40\n8 DONOWT 0 -1 0 0 0\n-1\n");
        let mut w = Fake::default();
        for pos in [(127, 192), (128, 191)] {
            w.at = Some(pos);
            frames(&mut v, &mut w, 50);
            assert_eq!(on(&v), (1, "GOTO"));
            assert!(w.paid.is_empty());
        }
        w.at = Some((128, 192));
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (8, "DONOWT"));
        frames(&mut v, &mut w, 1);
        assert_eq!(w.paid, [40]);
    }

    #[test]
    fn goto_rechecks_a_moving_target_on_the_expiry_frame_while_driving() {
        let mut v = vm("3 (100,100,4) FUTURECAR 18 0\n-1\n\
            1 PARKED_ON 3 0 0 0 0\n2 GOTO 3 8 -1 2 60\n8 DONOWT 0 -1 0 0 0\n-1\n");
        let mut w = Fake {
            block: Some((10, 10)),
            car: Some(7),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        assert_eq!(on(&v), (2, "GOTO"));
        let mut missed = v.clone();
        frames(&mut missed, &mut w, 1);
        assert!(missed.running().is_empty());
        assert!(w.paid.is_empty());
        w.made[0].at = (672 << 16, 672 << 16);
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (8, "DONOWT"));
        assert_eq!(w.paid, [60]);
    }

    #[test]
    fn goto_section_102_takes_the_timeout_branch_on_frame_1500() {
        let mut v = vm("200 (195,137,4) CORRECT_CAR_TRIG 3170 0 190\n-1\n\
            3165 GOTO 200 -1 3220 1500 0\n3220 DONOWT 0 -1 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1499);
        assert_eq!(on(&v), (3165, "GOTO"));
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (3220, "DONOWT"));
        assert!(w.paid.is_empty());
    }

    #[test]
    fn general_onscreen_takes_p2_with_pay_or_p3() {
        // As NYC's opening has it: p3 is its own label.
        let mut v = vm("3 (100,100,4) TELEPHONE 0 0\n-1\n\
            5 GENERAL_ONSCREEN 3 0 5 0 40\n6 DONOWT 0 0 0 0 0\n-1\n");
        // The view at rest reaches 261 pixels either side, edges in.
        let phone = 100 * 64 + 32;
        let mut w = Fake {
            at: Some((phone - 262, phone)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 3);
        assert_eq!(v.running(), vec![(0, 5, "GENERAL_ONSCREEN")]);
        assert!(w.paid.is_empty());
        w.at = Some((phone - 261, phone));
        frames(&mut v, &mut w, 1);
        assert_eq!(v.running(), vec![(0, 6, "DONOWT")]);
        assert_eq!(w.paid, vec![40]);
    }

    #[test]
    fn general_onscreen_rechecks_a_moving_car_and_an_unspawned_ped() {
        let mut v = vm(
            "3 (100,100,4) FUTURECAR 18 0\n4 (672,672,256) FUTUREPED 0 0\n-1\n\
            1 PARKED_ON 3 0 0 0 0\n2 GENERAL_ONSCREEN 3 3 2 0 20\n\
            3 GENERAL_ONSCREEN 4 4 3 0 30\n4 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake {
            block: Some((10, 10)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        assert_eq!(on(&v), (2, "GENERAL_ONSCREEN"));
        assert!(w.paid.is_empty());
        w.made[0].at = (672 << 16, 672 << 16);
        frames(&mut v, &mut w, 2);
        assert_eq!(on(&v), (4, "DONOWT"));
        assert_eq!(w.paid, [20, 30]);
    }

    #[test]
    fn powerup_on_reads_the_fallback_record_and_jumps_without_paying() {
        let mut v = vm(
            "7 (352,703,256) TARGET 2 30\n-1\n0 POWERUP_ON 9 2 0 0 500\n\
            1 DONOWT 0 0 0 0 0\n2 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert_eq!(w.crates, vec![([5, 10, 4], 2, 30)]);
        assert_eq!(v.running(), vec![(0, 2, "DONOWT")]);
        assert!(w.paid.is_empty());
    }

    #[test]
    fn powerup_on_without_any_declarations_still_advances() {
        let mut v = vm("-1\n0 POWERUP_ON 9 0 0 0 100\n1 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert!(w.crates.is_empty());
        assert!(w.paid.is_empty());
        assert_eq!(v.running(), vec![(0, 1, "DONOWT")]);
    }

    const ARROW_137: &str = "137 (7935,8736,256) TARGET 0 0\n-1\n\
        0 ARROW 137 0 0 0 0\n1 DONOWT 0 0 0 0 0\n-1\n";

    /// NYC's opening, as a DOSBox-X RAM snapshot (mission_arrow.probe)
    /// showed it: the player at (6752, 7648) on foot (depth 78), the arrow on
    /// `137 TARGET` far off and out of view, so 32 + 78/4 = 51 pixels out.
    #[test]
    fn the_arrow_stands_where_the_original_put_it() {
        let mut v = vm(ARROW_137);
        let mut w = Fake {
            at: Some((6752, 7648)),
            depth: Some(78),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 1);
        let a = v.arrow.unwrap();
        assert_eq!(a.target, [7935 << 16, 8736 << 16, 256 << 16]);
        assert_eq!(a.ease, 0);
        assert_eq!(a.at, Some((444_947_837, 503_494_081, 646)));
        w.at = Some((6792, 7648));
        frames(&mut v, &mut w, 1);
        assert_eq!(v.arrow.unwrap().at, Some((447_541_176, 503_523_967, 644)));
    }

    #[test]
    fn the_arrow_eases_out_to_a_target_in_view_and_back() {
        let mut v = vm(ARROW_137);
        // 200 pixels west of it, in view: the arrow points east (768).
        let mut w = Fake {
            at: Some((7735, 8736)),
            ..Fake::default()
        };
        let ease = |v: &Vm| v.arrow.unwrap().ease;
        frames(&mut v, &mut w, 11);
        assert_eq!(ease(&v), 88, "8 a frame");
        frames(&mut v, &mut w, 1);
        // d = 200 - 32 - 32 = 136 is within 88 + 32 + 20: it stops 32 short.
        assert_eq!(ease(&v), 116);
        let (x, y, a) = v.arrow.unwrap().at.unwrap();
        assert_eq!((x >> 16, y >> 16, a), (7735 + 168, 8736, 768));
        frames(&mut v, &mut w, 3);
        assert_eq!(ease(&v), 116, "it stays");
        // Out of view, it comes back 8 a frame, down to 0.
        w.at = Some((7935 - 600, 8736));
        frames(&mut v, &mut w, 14);
        assert_eq!(ease(&v), 4);
        frames(&mut v, &mut w, 1);
        assert_eq!(ease(&v), 0);
        let (x, _, _) = v.arrow.unwrap().at.unwrap();
        assert_eq!(x >> 16, 7935 - 600 + 52);
    }

    #[test]
    fn arrow_off_and_reset_take_the_arrow_away() {
        let mut v = vm("137 (7935,8736,256) TARGET 0 0\n-1\n\
            0 ARROW 137 0 0 0 0\n1 ARROW_OFF 0 0 0 0 0\n2 ARROW 137 0 0 0 0\n\
            3 RESET 0 0 0 0 0\n4 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert!(v.arrow.unwrap().at.is_some());
        frames(&mut v, &mut w, 1);
        assert!(v.arrow.is_none());
        frames(&mut v, &mut w, 2);
        assert!(v.arrow.is_none(), "RESET puts it out");
    }

    /// The commands run in the player's own slot, from command 0.
    fn on(vm: &Vm) -> (i32, &str) {
        let (_, label, name) = vm.running()[0];
        (label, name)
    }

    #[test]
    fn brief_shows_its_text_by_the_phone_and_moves_on_without_pay() {
        let mut v = vm("-1\n0 BRIEF 0 0 0 0 1002\n1 BRIEF 0 0 -5 40 999\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        assert_eq!(
            v.drain_briefs(),
            vec![Brief::Box {
                icon: BriefKind::Phone,
                key: 1002
            }]
        );
        assert!(w.paid.is_empty(), "p5 is the text, not pay");
        assert_eq!(on(&v), (1, "BRIEF"), "a key below 1000 stops the original");
        assert!(v.drain_log().iter().any(|l| l.contains("1 BRIEF waits")));
    }

    #[test]
    fn the_pager_and_the_big_card_show_and_cancel_briefing_takes_the_pager_down() {
        let mut v = vm(
            "-1\n0 P_BRIEF_TIMED 0 0 0 18 1500\n1 P_BRIEF 0 0 0 0 1400\n\
            2 MESSAGE_BRIEF 0 0 0 0 2501\n3 CANCEL_BRIEFING 0 0 0 0 40\n\
            4 P_BRIEF_TIMED 0 0 0 18 999\n-1\n",
        );
        let mut w = Fake::default();
        frames(&mut v, &mut w, 5);
        assert_eq!(
            v.drain_briefs(),
            vec![
                Brief::Pager {
                    key: 1500,
                    secs: Some(18)
                },
                Brief::Pager {
                    key: 1400,
                    secs: None
                },
                Brief::Big { key: 2501 },
                Brief::PagerOff,
            ]
        );
        assert_eq!(w.paid, vec![40], "CANCEL_BRIEFING alone pays");
        assert_eq!(
            on(&v),
            (4, "P_BRIEF_TIMED"),
            "a key below 1000 stops the original"
        );
    }

    /// NYC's second job's call: `72 TELEPHONE` and `210 ANSWER`.
    const CALL: &str = "72 1 (109,121,4) TELEPHONE 0 0\n-1\n\
        0 ANSWER 72 0 420 10 2500\n1 DONOWT 0 0 0 0 0\n420 DONOWT 0 0 0 0 0\n-1\n";

    #[test]
    fn answer_rings_every_51_frames_and_takes_p3_after_p4_rings() {
        let mut v = vm(CALL);
        let mut w = Fake {
            block: Some((100, 121)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 1);
        assert_eq!(w.phone_rings, vec![[109, 121, 4]], "it rings at once");
        assert_eq!(v.phones[0].frame, 3, "frame 2 arriving, rocked by the ring");
        assert_eq!(v.procs[0].state, 19, "p4 + 10, less a ring");
        assert_eq!(v.cmds[0].p[4], 1, "its p5 is a flag now");
        frames(&mut v, &mut w, 50);
        assert_eq!(w.phone_rings.len(), 1);
        frames(&mut v, &mut w, 1);
        assert_eq!(w.phone_rings.len(), 2, "a ring every 51 frames");
        assert_eq!(v.phones[0].frame, 2);
        // The tenth ring is the last.
        frames(&mut v, &mut w, 8 * 51 - 1);
        assert_eq!(on(&v), (0, "ANSWER"));
        frames(&mut v, &mut w, 1);
        assert_eq!(w.phone_rings.len(), 10);
        assert_eq!(on(&v), (420, "DONOWT"), "rung out: p3");
        assert_eq!(v.phones[0].frame, 1, "still");
        assert!(w.paid.is_empty(), "ANSWER never pays");
    }

    #[test]
    fn answer_takes_p2_once_he_picks_it_up_on_foot() {
        let mut v = vm(CALL);
        let (x, y) = (109 * 64 + 32, 121 * 64 + 32);
        let mut w = Fake {
            at: Some((x + 16, y)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        assert_eq!(on(&v), (0, "ANSWER"), "16 pixels off is too far");
        w.at = Some((x + 15, y - 15));
        w.car = Some(10);
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (0, "ANSWER"), "not from a car");
        w.car = None;
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (1, "DONOWT"));
        assert_eq!(v.phones[0].frame, 1, "still");
        assert_eq!(v.decls[0].handle, 0, "unlike MPHONE's, it keeps its handle");
        assert!(!v.phone_lock && !v.ringing);
        assert!(w.paid.is_empty());
        assert_eq!(v.procs[0].x2, 47, "the counter stays where it was");
    }

    #[test]
    fn the_ring_counter_carries_on_to_the_next_answer_in_the_slot() {
        let mut v = vm(
            "72 1 (109,121,4) TELEPHONE 0 0\n73 1 (120,121,4) TELEPHONE 0 0\n-1\n\
            0 ANSWER 72 0 420 10 0\n1 ANSWER 73 0 420 10 0\n420 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake {
            at: Some((109 * 64 + 32, 121 * 64 + 32)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (1, "ANSWER"), "answered as it first rang");
        w.at = None;
        w.block = Some((100, 100));
        w.phone_rings.clear();
        frames(&mut v, &mut w, 50);
        assert!(
            w.phone_rings.is_empty(),
            "the first phone's 50 frames run out"
        );
        frames(&mut v, &mut w, 1);
        assert_eq!(w.phone_rings, vec![[120, 121, 4]]);
    }

    #[test]
    fn answer_waits_on_a_phone_with_a_number_or_anything_else() {
        let mut v = vm(
            "72 1 (109,121,4) TELEPHONE 3 0\n73 (1,1,4) TARGET 0 0\n-1\n\
            0 ANSWER 72 0 420 10 0\n-1\n",
        );
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (0, "ANSWER"));
        assert!(w.phone_rings.is_empty());
        assert!(
            v.drain_log()
                .iter()
                .any(|l| l.contains("a phone with a number"))
        );
        let mut v = vm("73 (1,1,4) TARGET 0 0\n-1\n0 ANSWER 73 0 420 10 0\n-1\n");
        frames(&mut v, &mut w, 1);
        assert!(v.drain_log().iter().any(|l| l.contains("not a TELEPHONE")));
    }

    /// NYC's first job's car: `189 FUTURECAR`, model 18, turned 256.
    const CAR_189: &str = "189 (167,97,4) FUTURECAR 18 256\n-1\n";

    #[test]
    fn pixel_car_spawning_rebinds_on_success_and_preserves_the_binding_on_failure() {
        for (name, drivers) in [
            ("PIXEL_CAR_ON", &[7000, 7001][..]),
            ("PARKED_PIXELS_ON", &[]),
        ] {
            let mut v = vm(&format!(
                "20 (8240,8224,256) TARGET 18 256\n-1\n\
            0 {name} 20 2 9 3 100\n2 {name} 20 8 9 0 200\n\
            8 DONOWT 0 0 0 0 0\n9 DONOWT 0 0 0 0 0\n-1\n"
            ));
            let mut w = Fake::default();
            frames(&mut v, &mut w, 1);
            assert_eq!(v.bound_car(0), Some(0));
            let mut full = v.clone();
            w.no_room = true;
            frames(&mut full, &mut w, 1);
            assert_eq!(on(&full), (9, "DONOWT"));
            assert_eq!(full.bound_car(0), Some(0));
            assert_eq!(full.cars, [7000]);
            assert_eq!(w.paid, [100]);
            assert!(w.drivers_in.iter().eq(drivers.iter().take(1)));
            w.no_room = false;
            frames(&mut v, &mut w, 1);
            assert_eq!(v.bound_car(0), Some(1));
            assert_eq!(v.cars, [7000, 7001]);
            assert_eq!(w.paid, [100, 200]);
            assert_eq!(on(&v), (8, "DONOWT"));
            assert_eq!(w.drivers_in, drivers);
        }
    }

    #[test]
    fn parked_on_makes_the_futurecar_a_car_and_pays() {
        let mut v = vm(&format!(
            "{CAR_189}0 PARKED_ON 189 0 0 0 30\n1 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert_eq!(
            w.made,
            vec![FakeCar {
                handle: 7000,
                model: 18,
                block: [167, 97, 4],
                turn: 256,
                at: ((167 * 64 + 32) << 16, (97 * 64 + 32) << 16),
                health: 100,
            }]
        );
        assert_eq!(v.cars, vec![7000]);
        let d = &v.decls[0];
        assert_eq!((d.kind, d.handle), (Some(DeclKind::Car), 0), "now a CAR");
        assert_eq!(w.paid, vec![30]);
        assert_eq!(on(&v), (1, "DONOWT"));
    }

    #[test]
    fn lock_door_and_unlock_door_lock_the_made_car_pay_and_take_p2() {
        // [102]'s `602 PARKED_ON 136 16242` / `16242 LOCK_DOOR 136 603 -1 -1 0`,
        // later `647 UNLOCK_DOOR 136 614 -1 -1 0`.
        let mut v = vm(&format!(
            "{CAR_189}0 PARKED_ON 189 0 0 0 0\n1 LOCK_DOOR 189 3 -1 -1 20\n\
             2 DONOWT 0 0 0 0 0\n3 UNLOCK_DOOR 189 4 -1 -1 40\n4 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        assert_eq!(w.locks, vec![(7000, true), (7000, false)]);
        assert_eq!(w.paid, vec![20, 40]);
        assert_eq!(on(&v), (4, "DONOWT"), "each takes p2");
        assert!(v.log.iter().any(|l| l == "mission: car 189 locked"));
        assert!(v.log.iter().any(|l| l == "mission: car 189 unlocked"));
    }

    #[test]
    fn lock_door_of_an_unmade_car_changes_nothing_and_takes_p2() {
        let mut v = vm(&format!(
            "{CAR_189}0 LOCK_DOOR 189 2 1 0 5\n1 DONOWT 0 0 0 0 0\n2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert!(w.locks.is_empty());
        assert_eq!(w.paid, vec![5]);
        assert_eq!(on(&v), (2, "DONOWT"));
    }

    #[test]
    fn set_no_collide_and_set_collide_guard_the_made_car_pay_and_take_p2() {
        // [202]'s `4320 PARKED_ON 1200` / `4322 LOCK_DOOR 1200` /
        // `4330 SET_NO_COLLIDE 1200 0 0 0 0`. SET_COLLIDE is in no stock
        // section; it undoes it (AmiGTA1).
        let mut v = vm(&format!(
            "{CAR_189}0 PARKED_ON 189 0 0 0 0\n1 SET_NO_COLLIDE 189 3 -1 -1 20\n\
             2 DONOWT 0 0 0 0 0\n3 SET_COLLIDE 189 4 -1 -1 40\n4 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        assert_eq!(w.invulns, vec![(7000, true), (7000, false)]);
        assert_eq!(w.paid, vec![20, 40]);
        assert_eq!(on(&v), (4, "DONOWT"), "each takes p2");
        assert!(
            v.log
                .iter()
                .any(|l| l == "mission: car 189 cannot be damaged")
        );
        assert!(
            v.log
                .iter()
                .any(|l| l == "mission: car 189 can be damaged again")
        );
    }

    #[test]
    fn set_no_collide_of_an_unmade_car_changes_nothing_and_takes_p2() {
        let mut v = vm(&format!(
            "{CAR_189}0 SET_NO_COLLIDE 189 2 1 0 5\n1 DONOWT 0 0 0 0 0\n2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert!(w.invulns.is_empty());
        assert_eq!(w.paid, vec![5]);
        assert_eq!(on(&v), (2, "DONOWT"));
    }

    #[test]
    fn hunton_and_huntoff_set_the_made_car_hunting_pay_and_take_p2() {
        // [202]'s `3925 PARKED_ON 350` / `3926 DUMMYON 350` / `3927 HUNTON
        // 350 0 1 209 0` ... `3934 HUNTOFF 350 0 0 0 0`, and `3935 HUNTOFF
        // 351 -1 -1 0 0`, whose p2 of -1 ends the process. A mode of 0
        // counts as 1; 3 is the kamikaze.
        let mut v = vm(&format!(
            "{CAR_189}0 PARKED_ON 189 0 0 0 0\n1 HUNTON 189 2 1 209 30\n\
             2 HUNTON 189 3 0 209 0\n3 HUNTON 189 4 3 209 0\n\
             4 HUNTOFF 189 -1 -1 0 50\n5 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 6);
        assert_eq!(w.hunts, vec![(7000, 1), (7000, 1), (7000, 3), (7000, 0)]);
        assert_eq!(w.paid, vec![30, 50]);
        assert!(v.procs.iter().all(|p| !p.in_use), "p2 of -1 ends it");
        for line in [
            "mission: car 189 hunts the player",
            "mission: car 189 hunts the player, kamikaze",
            "mission: car 189 stops hunting",
        ] {
            assert!(v.log.iter().any(|l| l == line), "{line}");
        }
    }

    #[test]
    fn hunton_and_huntoff_of_an_unmade_car_change_nothing_and_take_p2() {
        let mut v = vm(&format!(
            "{CAR_189}0 HUNTON 189 1 1 209 5\n1 HUNTOFF 189 2 0 0 6\n2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert!(w.hunts.is_empty());
        assert_eq!(w.paid, vec![5, 6]);
        assert_eq!(on(&v), (2, "DONOWT"));
    }

    #[test]
    fn chopper_endpoint_is_kept_and_nothing_acts_on_it() {
        let mut v = vm("20010 1 (4800,128,0) CHOPPER_ENDPOINT 0 0\n-1\n\
            0 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        let d = &v.decls[0];
        assert_eq!(d.kind, Some(DeclKind::ChopperEndpoint));
        assert_eq!(d.pos, [4800, 128, 0]);
        assert!(DeclKind::ChopperEndpoint.read());
        assert!(w.made.is_empty() && w.paid.is_empty(), "no helicopter");
    }

    /// [202]'s three FUTURECARs for `1010 MODEL_HUNT 188 -1 0 3 0`.
    const HUNTERS_188: &str = "188 (225,21,4) FUTURECAR 0 0\n\
        189 (219,42,4) FUTURECAR 0 0\n190 (235,41,4) FUTURECAR 0 0\n-1\n";

    #[test]
    fn model_hunt_makes_bombed_kamikaze_model_cars_and_stays() {
        let mut v = vm(&format!(
            "{HUNTERS_188}0 MODEL_HUNT 188 -1 0 3 99\n1 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        let made: Vec<_> = w.made.iter().map(|c| (c.model, c.block)).collect();
        assert_eq!(
            made,
            vec![
                (HUNT_MODEL, [225, 21, 4]),
                (HUNT_MODEL, [219, 42, 4]),
                (HUNT_MODEL, [235, 41, 4]),
            ]
        );
        assert_eq!(w.drivers_in, vec![7000, 7001, 7002]);
        assert_eq!(w.bombs, vec![(7000, 3), (7001, 3), (7002, 3)]);
        assert_eq!(w.hunts, vec![(7000, 3), (7001, 3), (7002, 3)]);
        assert!(w.paid.is_empty(), "it never pays");
        assert_eq!(v.running().len(), 1, "p2 of -1 starts no child");
        assert_eq!(on(&v), (0, "MODEL_HUNT"), "it stays for good");
    }

    #[test]
    fn model_hunt_with_p2_carries_on_in_a_child_at_the_next_line() {
        // [202]'s `1540 MODEL_HUNT 246 0 0 2 0` → `1549 MOBILE_BRIEF`.
        let mut v = vm(&format!(
            "{HUNTERS_188}0 MODEL_HUNT 188 0 0 2 0\n1 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert_eq!(w.hunts, vec![(7000, 3), (7001, 3)]);
        let lines: Vec<_> = v.running().iter().map(|j| (j.1, j.2)).collect();
        assert_eq!(lines, vec![(0, "MODEL_HUNT"), (1, "DONOWT")]);
    }

    #[test]
    fn model_hunt_turns_off_a_wrecked_hunter_once_and_passes_over_made_cars() {
        // 188 is already made, so only 189 and 190 are; then 190 is wrecked.
        let mut v = vm(&format!(
            "{HUNTERS_188}0 PARKED_ON 188 0 0 0 0\n1 MODEL_HUNT 188 -1 0 3 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert_eq!(w.made.len(), 3);
        assert_eq!(w.hunts, vec![(7001, 3), (7002, 3)]);
        w.made[2].health = 0;
        frames(&mut v, &mut w, 3);
        assert_eq!(w.hunts, vec![(7001, 3), (7002, 3), (7002, 0)]);
        assert_eq!(on(&v), (1, "MODEL_HUNT"));
        assert!(v.log.iter().any(|l| l == "mission: hunter 190 wrecked"));
    }

    #[test]
    fn explode_car_blows_up_the_made_car_pays_and_takes_p2() {
        // [203]'s `1190 EXPLODE_CAR 1000 0 0 0 20000`, and [102]'s
        // `3220 EXPLODE_CAR 190 -1 0 0 0`, whose p2 of -1 ends the process.
        let mut v = vm(&format!(
            "{CAR_189}0 PARKED_ON 189 0 0 0 0\n1 EXPLODE_CAR 189 3 0 0 20000\n\
             2 DONOWT 0 0 0 0 0\n3 EXPLODE_CAR 189 -1 0 0 0\n4 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        assert_eq!(w.exploded, vec![7000, 7000]);
        assert_eq!(w.paid, vec![20000]);
        assert!(v.procs.iter().all(|p| !p.in_use), "p2 of -1 ends it");
        assert!(v.log.iter().any(|l| l == "mission: car 189 exploded"));
    }

    #[test]
    fn setbomb_fits_a_bomb_to_the_made_car_pays_and_takes_p2() {
        // [1]'s `3540 SETBOMB 297 0 0 6 0`, `3570 SETBOMB 297 0 0 0 20000`
        // (the disarm pays), and [202]'s `2902 SETBOMB 295 -1 -1 2 0`, whose
        // p2 of -1 ends the process.
        let mut v = vm(&format!(
            "{CAR_189}0 PARKED_ON 189 0 0 0 0\n1 SETBOMB 189 0 0 6 0\n\
             2 SETBOMB 189 0 0 0 20000\n3 SETBOMB 189 -1 -1 2 0\n4 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 4);
        assert_eq!(w.bombs, vec![(7000, 6), (7000, 0), (7000, 2)]);
        assert_eq!(w.paid, vec![20000]);
        assert!(v.procs.iter().all(|p| !p.in_use), "p2 of -1 ends it");
        assert!(v.log.iter().any(|l| l == "mission: car 189 bomb 6"));
    }

    #[test]
    fn setbomb_of_an_unmade_car_changes_nothing_and_takes_p2() {
        let mut v = vm(&format!(
            "{CAR_189}0 SETBOMB 189 2 1 4 5\n1 DONOWT 0 0 0 0 0\n2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert!(w.bombs.is_empty());
        assert_eq!(w.paid, vec![5]);
        assert_eq!(on(&v), (2, "DONOWT"));
    }

    #[test]
    fn armedmess_and_disarmmess_show_the_bomb_texts_and_move_on() {
        // [2]'s `3550 ARMEDMESS 0 0 0 0 0` and `3590 DISARMMESS 0 0 0 0 0`.
        let mut v = vm("-1\n0 ARMEDMESS 0 0 0 0 0\n\
             1 DISARMMESS 0 3 0 0 7\n2 DONOWT 0 0 0 0 0\n3 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert_eq!(w.bomb_texts, vec![true, false]);
        assert_eq!(w.paid, vec![7]);
        assert_eq!(on(&v), (3, "DONOWT"));
    }

    #[test]
    fn remap_car_repaints_the_made_car_pays_and_takes_p2() {
        // MISSUK.INI's `3298 REMAP_CAR 1001 0 0 1 0` after its PARKED_ON,
        // and `3307 REMAP_CAR 1010 -1 -1 3 0`, whose p2 of -1 ends the
        // process. An unmade car is left alone but still pays.
        let mut v = vm(
            "189 (167,97,4) FUTURECAR 18 256\n190 (168,97,4) FUTURECAR 18 256\n-1\n\
             0 PARKED_ON 189 0 0 0 0\n1 REMAP_CAR 189 0 0 1 10\n\
             2 REMAP_CAR 190 0 0 2 5\n3 REMAP_CAR 189 -1 -1 3 0\n4 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake::default();
        frames(&mut v, &mut w, 4);
        assert_eq!(w.repaints, [(7000, 1), (7000, 3)]);
        assert_eq!(w.paid, [10, 5]);
        assert!(v.procs.iter().all(|p| !p.in_use), "p2 of -1 ends it");
        assert!(v.log.iter().any(|l| l == "mission: car 189 repainted 1"));
    }

    #[test]
    fn explode_car_of_an_unmade_car_changes_nothing_and_takes_p2() {
        let mut v = vm(&format!(
            "{CAR_189}0 EXPLODE_CAR 189 2 1 0 5\n1 DONOWT 0 0 0 0 0\n2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert!(w.exploded.is_empty());
        assert_eq!(w.paid, vec![5]);
        assert_eq!(on(&v), (2, "DONOWT"));
    }

    #[test]
    fn dummyon_drives_the_made_car_off_pays_and_takes_p2() {
        // [202]'s `471 DUMMYON 225 0 0 0 0` after its PARKED_ON, and [2]'s
        // `5500 DUMMYON 215 -1 -1 0 0`, whose p2 of -1 ends the process.
        let mut v = vm(&format!(
            "{CAR_189}0 PARKED_ON 189 0 0 0 0\n1 DUMMYON 189 0 0 0 30\n\
             2 DUMMYON 189 -1 -1 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        assert_eq!(w.dummied, vec![7000, 7000]);
        assert_eq!(w.paid, vec![30]);
        assert!(v.procs.iter().all(|p| !p.in_use), "p2 of -1 ends it");
        assert!(v.log.iter().any(|l| l == "mission: car 189 driving"));
    }

    #[test]
    fn dummyon_of_an_unmade_car_changes_nothing_and_takes_p2() {
        let mut v = vm(&format!(
            "{CAR_189}0 DUMMYON 189 2 1 0 5\n1 DONOWT 0 0 0 0 0\n2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert!(w.dummied.is_empty());
        assert_eq!(w.paid, vec![5]);
        assert_eq!(on(&v), (2, "DONOWT"));
    }

    /// Car 189 and three places: a `DUM_MISSION_TRIG` watching it, a
    /// `TARGET` (in pixels) and a `DUMMY`.
    const SENDTO_DECLS: &str = "189 (167,97,4) FUTURECAR 18 256\n\
        190 (170,100,3) DUM_MISSION_TRIG 50 2 189\n\
        191 (6464,6496,256) TARGET 0 0\n192 (160,90,3) DUMMY 0 0\n-1\n";

    #[test]
    fn sendto_sends_the_made_car_to_its_place_pays_and_takes_p2() {
        // [2]'s `9530 SENDTO 277 -1 -1 282 0`, to a DUM_MISSION_TRIG;
        // [102]'s `574 SENDTO 131 0 0 132 0`, to a DUMMY.
        let mut v = vm(&format!(
            "{SENDTO_DECLS}0 PARKED_ON 189 0 0 0 0\n1 ENABLE 190 0 0 0 0\n\
             2 SENDTO 189 0 0 190 30\n\
             3 SENDTO 189 0 0 191 0\n4 SENDTO 189 -1 -1 192 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 5);
        assert_eq!(
            w.cars_sent,
            vec![(7000, 170, 100), (7000, 101, 101), (7000, 160, 90)]
        );
        assert_eq!(w.paid, vec![30]);
        assert!(v.procs.iter().all(|p| !p.in_use), "p2 of -1 ends it");
        assert!(
            v.log
                .iter()
                .any(|l| l == "mission: car 189 sent to 190 at (170,100)")
        );
    }

    #[test]
    fn sendto_with_the_trigger_first_or_an_unmade_car_sends_nothing_and_takes_p2() {
        // [103]'s `365 SENDTO 235 0 0 225 0`: p1 the trigger, p4 the car.
        // DOSBox-X: the car is not sent (docs/M6B_PROBES.md, SENDTO).
        let mut v = vm(&format!(
            "{SENDTO_DECLS}0 SENDTO 189 2 1 190 5\n1 DONOWT 0 0 0 0 0\n\
             2 PARKED_ON 189 0 0 0 0\n3 SENDTO 190 0 0 189 0\n4 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        assert!(w.cars_sent.is_empty());
        assert_eq!(w.paid, vec![5]);
        assert_eq!(on(&v), (4, "DONOWT"));
    }

    #[test]
    fn sendto_a_disabled_trigger_sends_nothing_and_takes_p2() {
        // DOSBox-X: with its DUM_MISSION_TRIG not yet ENABLEd, SENDTO left
        // the car to drive on as traffic; ENABLEd first, it was sent
        // (docs/M6B_PROBES.md, SENDTO). [202]'s `1596 ENABLE 275` /
        // `1597 SENDTO 251 -1 0 275`.
        let mut v = vm(&format!(
            "{SENDTO_DECLS}0 PARKED_ON 189 0 0 0 0\n1 SENDTO 189 0 0 190 5\n\
             2 DISABLE 190 0 0 0 0\n3 SENDTO 189 0 0 190 0\n\
             4 ENABLE 190 0 0 0 0\n5 SENDTO 189 0 0 190 0\n6 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 6);
        assert_eq!(w.cars_sent, vec![(7000, 170, 100)], "only once enabled");
        assert_eq!(w.paid, vec![5]);
        assert_eq!(on(&v), (6, "DONOWT"));
    }

    #[test]
    fn car_on_makes_the_car_with_its_driver_in_it_pays_and_takes_p2() {
        // [103]'s `5500 CAR_ON 1280 0 0 0 0`, whose driver `5516
        // GET_DRIVER_INFO 1280` binds with no DUMMYON first (DOSBox-X,
        // docs/M6B_PROBES.md, CAR_ON).
        let mut v = vm(&format!(
            "{CAR_189}0 CAR_ON 189 2 1 0 40\n1 DONOWT 0 0 0 0 0\n2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert_eq!(w.made.len(), 1);
        assert_eq!((w.made[0].model, w.made[0].block), (18, [167, 97, 4]));
        assert_eq!(w.drivers_in, vec![7000]);
        assert_eq!(w.paid, vec![40]);
        assert_eq!(on(&v), (2, "DONOWT"));
        assert!(
            v.log
                .iter()
                .any(|l| l == "mission: car 189 parked, its driver in it")
        );
        // PARKED_ON sits nobody in it.
        let mut v = vm(&format!(
            "{CAR_189}0 PARKED_ON 189 0 0 0 0\n1 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert_eq!(w.made.len(), 1);
        assert!(w.drivers_in.is_empty());
    }

    #[test]
    fn a_dum_mission_trig_waits_for_enable_then_fires_on_its_car_not_on_him() {
        // [2]'s `618 (23,148,3) DUM_MISSION_TRIG 7700 3 319`, enabled by
        // `7233 ENABLE 618` once the car exists. DOSBox-X: none fires
        // before its ENABLE, and the car, not the player, sets it off.
        let mut v = vm(&format!(
            "{SENDTO_DECLS}0 PARKED_ON 189 0 0 0 0\n1 SURVIVE 0 0 0 6 0\n\
             2 ENABLE 190 0 0 0 0\n3 DONOWT 0 0 0 0 0\n\
             50 DISABLE 190 0 0 0 0\n51 SURVIVE 0 -1 0 1000 0\n-1\n"
        ));
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        assert_eq!(v.triggers[0].arg, 189);
        // He stands on its block throughout: he never sets it off.
        let mut w = Fake {
            block: Some((170, 100)),
            ..Fake::default()
        };
        let at = |bx: i32, by: i32| ((bx * 64 + 32) << 16, (by * 64 + 32) << 16);
        // The car made, then within two blocks: disarmed, nothing.
        frames(&mut v, &mut w, 2);
        w.made[0].at = at(172, 98);
        frames(&mut v, &mut w, 2);
        assert!(jobs(&v).is_empty());
        // Enabled by frame 9, the car three blocks off: nothing.
        w.made[0].at = at(173, 100);
        frames(&mut v, &mut w, 6);
        assert_eq!(on(&v), (3, "DONOWT"));
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        assert!(jobs(&v).is_empty());
        // He drives it in: nothing while he is at the wheel.
        w.made[0].at = at(171, 101);
        w.driving = Some(7000);
        frames(&mut v, &mut w, 2);
        assert!(jobs(&v).is_empty());
        // He gets out and walks off; it stands within two blocks: it fires.
        w.driving = None;
        w.block = Some((200, 200));
        frames(&mut v, &mut w, 2);
        assert_eq!(jobs(&v), vec![(4, 51, "SURVIVE")]);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
    }

    #[test]
    fn a_correct_mod_trig_entered_in_the_wrong_car_waits_until_disable_and_enable_re_arm_it() {
        // DOSBox-X's `ppc-modrc` run (docs/M6B_PROBES.md, CORRECT_MOD_TRIG):
        // he drives a model 4 into two model 47 squares, both go firing;
        // a `TRIGGER` nine blocks off `DISABLE`s and `ENABLE`s the second,
        // which reads armed again; in the model car (47) there, only the
        // first starts its line.
        let script = "20 (34,128,4) CORRECT_MOD_TRIG 200 1 47\n\
            21 (34,128,4) CORRECT_MOD_TRIG 210 1 47\n\
            24 (43,128,4) TRIGGER 240 1\n-1\n\
            0 DONOWT 0 0 0 0 0\n\
            200 DISABLE 20 -1 0 0 100\n\
            210 DISABLE 21 -1 0 0 1000\n\
            240 DISABLE 24 0 0 0 0\n241 DISABLE 21 0 0 0 0\n242 ENABLE 21 -1 0 0 0\n-1\n";
        let mut v = vm(script);
        let mut w = Fake {
            block: Some((34, 127)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        assert_eq!(v.triggers[0].arg, 47);
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        // On foot in the square: nothing.
        w.block = Some((34, 128));
        frames(&mut v, &mut w, 2);
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        // In the wrong car: both go firing, and stay so as he drives off.
        w.car = Some(4);
        frames(&mut v, &mut w, 2);
        assert_eq!(v.triggers[0].state, TriggerState::Firing);
        assert_eq!(v.triggers[1].state, TriggerState::Firing);
        w.block = Some((43, 128));
        frames(&mut v, &mut w, 3);
        assert_eq!(v.triggers[0].state, TriggerState::Firing);
        assert_eq!(v.triggers[1].state, TriggerState::Armed);
        assert_eq!(v.triggers[2].state, TriggerState::Disabled);
        // In the model car, out of their square: the first starts its line.
        w.car = Some(47);
        frames(&mut v, &mut w, 3);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        assert_eq!(v.triggers[1].state, TriggerState::Armed);
        assert_eq!(w.paid, vec![100]);
    }

    #[test]
    fn correct_mod_trig_checks_the_model_after_entering_its_square() {
        for (label, line, model, x, y) in [(3270, 5062, 4, 192, 89), (14030, 24080, 22, 68, 197)] {
            let script = format!(
                "{label} ({x},{y},4) CORRECT_MOD_TRIG {line} 1 {model}\n-1\n\
                0 DONOWT 0 0 0 0 0\n{line} DISABLE {label} 0 0 0 0\n\
                {} SURVIVE 0 -1 0 1000 0\n-1\n",
                line + 1
            );
            let mut v = vm(&script);
            let mut w = Fake {
                block: Some((x, y)),
                ..Fake::default()
            };
            frames(&mut v, &mut w, 2);
            assert_eq!(v.triggers[0].state, TriggerState::Armed);
            w.block = Some((x + 2, y));
            w.car = Some(model);
            frames(&mut v, &mut w, 2);
            assert!(jobs(&v).is_empty());

            w.block = Some((x + 1, y - 1));
            let mut direct = v.clone();
            frames(&mut direct, &mut w, 2);
            assert_eq!(jobs(&direct), vec![(4, line + 1, "SURVIVE")]);

            w.car = Some(31);
            frames(&mut v, &mut w, 2);
            assert_eq!(v.triggers[0].state, TriggerState::Firing);
            w.block = Some((x + 3, y));
            w.car = None;
            frames(&mut v, &mut w, 2);
            assert!(jobs(&v).is_empty());
            w.car = Some(model);
            frames(&mut v, &mut w, 2);
            assert_eq!(jobs(&v), vec![(4, line + 1, "SURVIVE")]);
            assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        }
    }

    #[test]
    fn a_correct_car_trig_waits_for_enable_then_fires_when_he_drives_its_car_into_its_square() {
        // [102]'s `3040 (59,58,3) CORRECT_CAR_TRIG 257 0 118`, its radius
        // widened to 2 to test the square's edge. Its line opens by
        // `DISABLE`-ing it, as `257 DISABLE 3040` does.
        let mut v = vm("118 (59,58,3) FUTURECAR 55 512\n\
            3040 (59,58,3) CORRECT_CAR_TRIG 257 2 118\n-1\n\
            0 PARKED_ON 118 0 0 0 0\n1 SURVIVE 0 0 0 4 0\n\
            2 ENABLE 3040 0 0 0 0\n3 DONOWT 0 0 0 0 0\n\
            257 DISABLE 3040 0 0 0 0\n258 SURVIVE 0 -1 0 1000 0\n-1\n");
        assert_eq!(v.triggers[0].kind, TYPE_CORRECT_CAR_TRIG);
        assert_eq!(v.triggers[0].arg, 118);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        // Before its car exists, and then at its wheel on its block before
        // the ENABLE: nothing.
        let mut w = Fake {
            block: Some((59, 58)),
            driving: Some(7000),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 3);
        assert_eq!(w.made[0].handle, 7000);
        assert!(jobs(&v).is_empty());
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        // Enabled; on foot in its square: nothing.
        w.driving = None;
        frames(&mut v, &mut w, 6);
        assert_eq!(on(&v), (3, "DONOWT"));
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        assert!(jobs(&v).is_empty());
        // At the wheel of some other car there: nothing.
        w.driving = Some(1);
        frames(&mut v, &mut w, 2);
        assert!(jobs(&v).is_empty());
        // At the wheel of its car one block outside the square: nothing.
        w.driving = Some(7000);
        w.block = Some((62, 58));
        frames(&mut v, &mut w, 2);
        assert!(jobs(&v).is_empty());
        // On the square's corner: it fires, and its line disables it.
        w.block = Some((61, 56));
        frames(&mut v, &mut w, 2);
        assert_eq!(jobs(&v), vec![(4, 258, "SURVIVE")]);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
    }

    #[test]
    fn a_correct_car_trig_follows_a_car_bound_to_a_dummy_and_re_arms_when_its_line_ends() {
        // [102]'s `252 (198,136,4) CORRECT_CAR_TRIG 6910 1 248`: 248 is a
        // `DUMMY` that `GET_CAR_INFO` binds to the car he drives. Here its
        // line does not disable it, so it starts again on a later visit.
        let mut v = vm("2 1 (6,9,4) PLAYER 1 0\n248 (0,0,0) DUMMY 0 0\n\
            252 (198,136,4) CORRECT_CAR_TRIG 6910 1 248\n-1\n\
            0 GET_CAR_INFO 2 1 1 248 0\n1 ENABLE 252 0 0 0 0\n2 DONOWT 0 0 0 0 0\n\
            6910 SURVIVE 0 -1 0 2 0\n-1\n");
        let mut w = Fake {
            block: Some((10, 10)),
            driving: Some(72),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 3);
        assert_eq!(on(&v), (2, "DONOWT"));
        assert_eq!(v.bound_car(v.decl_index(248)), Some(0));
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        assert!(jobs(&v).is_empty());
        // He drives it in, edge included: it fires.
        w.block = Some((199, 137));
        frames(&mut v, &mut w, 1);
        assert_eq!(jobs(&v), vec![(4, 6910, "SURVIVE")]);
        assert_eq!(v.triggers[0].state, TriggerState::Started);
        // He drives out; the line ends and puts it back.
        w.block = Some((200, 136));
        frames(&mut v, &mut w, 6);
        assert!(jobs(&v).is_empty());
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        // Back in: it fires again.
        w.block = Some((198, 136));
        frames(&mut v, &mut w, 1);
        assert_eq!(jobs(&v), vec![(4, 6910, "SURVIVE")]);
    }

    #[test]
    fn set_killtrig_on_a_correct_car_trig_ends_the_linked_process() {
        let mut v = vm("118 (5,5,4) FUTURECAR 55 0\n\
            160 (5,5,4) CORRECT_CAR_TRIG 300 0 118\n-1\n\
            0 PARKED_ON 118 0 0 0 0\n1 KICKSTART 100 0 0 -1 -1\n\
            2 SET_KILLTRIG 160 0 0 1 1\n3 ENABLE 160 0 0 0 0\n4 DONOWT 0 0 0 0 0\n\
            100 DONOWT 0 0 0 0 0\n300 DISABLE 160 -1 0 0 100\n-1\n");
        let mut w = Fake {
            block: Some((9, 9)),
            driving: Some(7000),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 5);
        assert_eq!(on(&v), (4, "DONOWT"));
        assert!(v.procs[4].in_use);
        w.block = Some((5, 5));
        frames(&mut v, &mut w, 1);
        assert_eq!(w.paid, [100]);
        assert!(!v.procs[4].in_use);
    }

    #[test]
    fn a_cardestroy_trig_waits_for_enable_then_fires_when_its_car_is_wrecked_in_its_square() {
        // [202]'s `290 (69,6,4) CARDESTROY_TRIG 2225 4 283` on bomb truck
        // `283 FUTURECAR 44 256`, its radius cut to 1 to test the square's
        // edge. Its line opens by `DISABLE`-ing it, as `2225 DISABLE 290`.
        let mut v = vm("283 (20,150,4) FUTURECAR 44 256\n\
            290 (69,6,4) CARDESTROY_TRIG 2225 1 283\n-1\n\
            0 PARKED_ON 283 0 0 0 0\n1 SURVIVE 0 0 0 10 0\n\
            2 ENABLE 290 0 0 0 0\n3 DONOWT 0 0 0 0 0\n\
            2225 DISABLE 290 0 0 0 0\n2226 SURVIVE 0 -1 0 1000 0\n-1\n");
        assert_eq!(v.triggers[0].kind, TYPE_CARDESTROY_TRIG);
        assert_eq!(v.triggers[0].arg, 283);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        let at = |bx: i32, by: i32| ((bx * 64 + 32) << 16, (by * 64 + 32) << 16);
        let mut w = Fake {
            block: Some((5, 5)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        assert_eq!(w.made[0].handle, 7000);
        // Wrecked in its square before the ENABLE: nothing.
        w.made[0].at = at(69, 6);
        w.made[0].health = 0;
        frames(&mut v, &mut w, 2);
        assert!(jobs(&v).is_empty());
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        // Whole again, and enabled: there, nothing.
        w.made[0].health = 100;
        frames(&mut v, &mut w, 12);
        assert_eq!(on(&v), (3, "DONOWT"));
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        assert!(jobs(&v).is_empty());
        // Wrecked one block outside the square: nothing.
        w.made[0].at = at(71, 6);
        w.made[0].health = 0;
        frames(&mut v, &mut w, 2);
        assert!(jobs(&v).is_empty());
        // Wrecked on the square's corner with him still at its wheel:
        // nothing.
        w.made[0].at = at(70, 7);
        w.driving = Some(7000);
        frames(&mut v, &mut w, 2);
        assert!(jobs(&v).is_empty());
        // Out of it, the wreck still there: it fires, and its line
        // disables it.
        w.driving = None;
        frames(&mut v, &mut w, 2);
        assert_eq!(jobs(&v), vec![(4, 2226, "SURVIVE")]);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
    }

    #[test]
    fn a_cardestroy_trig_whose_car_was_never_made_or_is_gone_never_fires() {
        let mut v = vm("283 (5,5,4) FUTURECAR 44 0\n284 (5,5,4) FUTURECAR 44 0\n\
            290 (5,5,4) CARDESTROY_TRIG 300 2 283\n291 (5,5,4) CARDESTROY_TRIG 301 2 284\n-1\n\
            0 PARKED_ON 284 0 0 0 0\n1 ENABLE 290 0 0 0 0\n2 ENABLE 291 0 0 0 0\n\
            3 DONOWT 0 0 0 0 0\n300 DONOWT 0 0 0 0 0\n301 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake {
            block: Some((5, 5)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 4);
        assert_eq!(on(&v), (3, "DONOWT"));
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        assert_eq!(v.triggers[1].state, TriggerState::Armed);
        // 284's car is gone: the world has no position for it, and calls
        // it written off.
        w.made.clear();
        frames(&mut v, &mut w, 4);
        assert!(jobs(&v).is_empty());
    }

    #[test]
    fn set_killtrig_on_a_cardestroy_trig_ends_the_linked_process() {
        // As [202]'s `2630 SET_KILLTRIG 290 -1 -1 2621 1`.
        let mut v = vm("283 (5,5,4) FUTURECAR 44 0\n\
            290 (5,5,4) CARDESTROY_TRIG 300 0 283\n-1\n\
            0 PARKED_ON 283 0 0 0 0\n1 KICKSTART 100 0 0 -1 -1\n\
            2 SET_KILLTRIG 290 0 0 1 1\n3 ENABLE 290 0 0 0 0\n4 DONOWT 0 0 0 0 0\n\
            100 DONOWT 0 0 0 0 0\n300 DISABLE 290 -1 0 0 100\n-1\n");
        let mut w = Fake {
            block: Some((9, 9)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 5);
        assert_eq!(on(&v), (4, "DONOWT"));
        assert!(v.procs[4].in_use);
        w.made[0].health = 0;
        frames(&mut v, &mut w, 1);
        assert_eq!(w.paid, [100]);
        assert!(!v.procs[4].in_use);
    }

    /// [103]'s `1010 (0,0,0) GUN_SCREEN_TRIG 3910 980` on
    /// `980 (1792,7168,256) FUTUREPED 14 0`; its line opens by `DISABLE`-ing
    /// it, as `3910 DISABLE 1010`.
    const GUN_SCREEN_DECLS: &str = "980 (1792,7168,256) FUTUREPED 14 0\n\
        1010 (0,0,0) GUN_SCREEN_TRIG 3910 980\n-1\n";

    /// The man of [`GUN_SCREEN_DECLS`] where he was made, in the original's
    /// 16.16 pixels, moved `dx` pixels east.
    fn gun_screen_man(dx: i32) -> Option<[i32; 3]> {
        Some([(1792 + dx) << 16, 7168 << 16, 256 << 16])
    }

    #[test]
    fn a_gun_screen_trig_waits_for_enable_then_fires_on_a_shot_on_foot_with_its_man_on_screen() {
        let mut v = vm(&format!(
            "{GUN_SCREEN_DECLS}0 PED_ON 980 0 0 0 0\n1 SURVIVE 0 0 0 10 0\n\
             2 ENABLE 1010 0 0 0 0\n3 DONOWT 0 0 0 0 0\n\
             3910 DISABLE 1010 0 0 0 0\n3911 SURVIVE 0 -1 0 1000 0\n-1\n"
        ));
        assert_eq!(v.triggers[0].kind, TYPE_GUN_SCREEN_TRIG);
        assert_eq!(v.triggers[0].arg, 980);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        // He stands a block from the man, whose pixel is in his view
        // (522 by 390 round him).
        let mut w = Fake {
            block: Some((28, 112)),
            spawns_peds: true,
            ped: gun_screen_man(0),
            fired: true,
            ..Fake::default()
        };
        // Made, on screen, shot at, before the ENABLE: nothing (DOSBox-X).
        frames(&mut v, &mut w, 2);
        assert!(jobs(&v).is_empty());
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        // Enabled, on screen, no shot: nothing.
        w.fired = false;
        frames(&mut v, &mut w, 12);
        assert_eq!(on(&v), (3, "DONOWT"));
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        assert!(jobs(&v).is_empty());
        // A shot with the man 400 pixels east, off screen: nothing.
        w.fired = true;
        w.ped = gun_screen_man(400);
        frames(&mut v, &mut w, 2);
        assert!(jobs(&v).is_empty());
        // On screen again, the shot from a car: nothing.
        w.ped = gun_screen_man(0);
        w.car = Some(10);
        frames(&mut v, &mut w, 2);
        assert!(jobs(&v).is_empty());
        // On foot: it fires, and its line disables it.
        w.car = None;
        frames(&mut v, &mut w, 2);
        assert_eq!(jobs(&v), vec![(4, 3911, "SURVIVE")]);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
    }

    #[test]
    fn a_gun_screen_trig_waits_while_its_man_is_unmade_or_dead_and_rearms_on_minus_one() {
        let mut v = vm(&format!(
            "{GUN_SCREEN_DECLS}0 ENABLE 1010 0 0 0 0\n1 SURVIVE 0 0 0 4 0\n\
             2 PED_ON 980 0 0 0 0\n3 DONOWT 0 0 0 0 0\n\
             3910 SURVIVE 0 -1 0 4 0\n-1\n"
        ));
        let mut w = Fake {
            block: Some((28, 112)),
            spawns_peds: true,
            ped: gun_screen_man(0),
            fired: true,
            ..Fake::default()
        };
        // Enabled, shot at, his declared place on screen, but not made:
        // nothing.
        frames(&mut v, &mut w, 4);
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        assert!(jobs(&v).is_empty());
        // Made, but dead: nothing.
        w.dead_peds.push(9001);
        frames(&mut v, &mut w, 8);
        assert_eq!(on(&v), (3, "DONOWT"));
        assert!(jobs(&v).is_empty());
        // Alive: it fires once, and its line's -1 puts it back.
        w.dead_peds.clear();
        frames(&mut v, &mut w, 1);
        assert_eq!(jobs(&v), vec![(4, 3910, "SURVIVE")]);
        assert_eq!(v.triggers[0].state, TriggerState::Started);
        w.fired = false;
        frames(&mut v, &mut w, 10);
        assert!(jobs(&v).is_empty());
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
    }

    /// [103]'s patrol: `9500 (13888,7104,256) FUTUREPED 0 0` and
    /// `9550 (187,172,4) DUM_PED_BLOCK_TRIG 31100 3 9500`, whose line opens
    /// by `DISABLE`-ing it, as `31100 DISABLE 9550`.
    const DUM_PED_BLOCK_DECLS: &str = "9500 (13888,7104,256) FUTUREPED 0 0\n\
        9550 (187,172,4) DUM_PED_BLOCK_TRIG 31100 3 9500\n-1\n";

    /// A man at the centre of block (`bx`, `by`), in 16.16 pixels.
    fn man_on_block(bx: i32, by: i32) -> Option<[i32; 3]> {
        Some([(bx * 64 + 32) << 16, (by * 64 + 32) << 16, 254 << 16])
    }

    #[test]
    fn a_dum_ped_block_trig_starts_armed_and_fires_once_its_man_is_on_its_square() {
        let mut v = vm(&format!(
            "{DUM_PED_BLOCK_DECLS}0 SURVIVE 0 0 0 4 0\n1 PED_ON 9500 0 0 0 0\n\
             2 DONOWT 0 0 0 0 0\n\
             31100 DISABLE 9550 0 0 0 0\n31101 SURVIVE 0 -1 0 1000 0\n-1\n"
        ));
        assert_eq!(v.triggers[0].kind, TYPE_DUM_PED_BLOCK_TRIG);
        assert_eq!(v.triggers[0].arg, 9500);
        assert_eq!(v.triggers[0].line, 31100);
        assert_eq!(v.triggers[0].radius, 3);
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        // He stands far off; the man's slot reads inside the square, but he
        // is not made yet: nothing.
        let mut w = Fake {
            block: Some((10, 10)),
            spawns_peds: true,
            ped: man_on_block(187, 172),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 4);
        assert!(jobs(&v).is_empty());
        // Made, one block outside the square: nothing.
        w.ped = man_on_block(191, 172);
        frames(&mut v, &mut w, 4);
        assert_eq!(on(&v), (2, "DONOWT"));
        assert!(jobs(&v).is_empty());
        // On its corner, three blocks off each way: it fires, and its line
        // disables it.
        w.ped = man_on_block(190, 169);
        frames(&mut v, &mut w, 2);
        assert_eq!(jobs(&v), vec![(4, 31101, "SURVIVE")]);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
    }

    #[test]
    fn a_dum_ped_block_trig_waits_while_its_man_is_dead_and_rearms_on_minus_one() {
        let mut v = vm(&format!(
            "{DUM_PED_BLOCK_DECLS}0 PED_ON 9500 0 0 0 0\n1 DONOWT 0 0 0 0 0\n\
             31100 SURVIVE 0 -1 0 4 0\n-1\n"
        ));
        let mut w = Fake {
            block: Some((10, 10)),
            spawns_peds: true,
            ped: man_on_block(187, 172),
            dead_peds: vec![9001],
            ..Fake::default()
        };
        // Dead on its block: nothing.
        frames(&mut v, &mut w, 8);
        assert_eq!(on(&v), (1, "DONOWT"));
        assert!(jobs(&v).is_empty());
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        // Alive: it fires, and its line's -1 puts it back.
        w.dead_peds.clear();
        frames(&mut v, &mut w, 1);
        assert_eq!(jobs(&v), vec![(4, 31100, "SURVIVE")]);
        assert_eq!(v.triggers[0].state, TriggerState::Started);
        w.ped = man_on_block(200, 172);
        frames(&mut v, &mut w, 10);
        assert!(jobs(&v).is_empty());
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
    }

    #[test]
    fn a_dum_ped_block_trig_waits_while_disabled_and_set_killtrig_ends_the_linked_process() {
        let mut v = vm(&format!(
            "{DUM_PED_BLOCK_DECLS}0 PED_ON 9500 0 0 0 0\n1 KICKSTART 100 0 0 -1 -1\n\
             2 SET_KILLTRIG 9550 0 0 1 1\n3 DISABLE 9550 0 0 0 0\n4 SURVIVE 0 0 0 4 0\n\
             5 ENABLE 9550 0 0 0 0\n6 DONOWT 0 0 0 0 0\n\
             100 DONOWT 0 0 0 0 0\n31100 DISABLE 9550 -1 0 0 100\n-1\n"
        ));
        let mut w = Fake {
            block: Some((10, 10)),
            spawns_peds: true,
            ped: man_on_block(200, 174),
            ..Fake::default()
        };
        // Disabled, then the man walks into its square: nothing.
        while v.triggers[0].state != TriggerState::Disabled {
            frames(&mut v, &mut w, 1);
            assert!(w.paid.is_empty());
        }
        w.ped = man_on_block(185, 174);
        frames(&mut v, &mut w, 2);
        assert!(w.paid.is_empty());
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        assert!(v.procs[4].in_use);
        // Enabled after the wait: it fires, pays, and the linked process
        // ends.
        frames(&mut v, &mut w, 10);
        assert_eq!(w.paid, [100]);
        assert!(!v.procs[4].in_use);
    }

    /// [102]'s `280 (0,0,0) PEDCAR_TRIG 1500 165 162`: man
    /// `165 (10590,8734,256) FUTUREPED 0 0` and car
    /// `162 (165,134,4) FUTURECAR 1 256`. 163 is a second car and 166 a
    /// second man, as no stock section has them.
    const PEDCAR_DECLS: &str = "162 (165,134,4) FUTURECAR 1 256\n\
        163 (167,134,4) FUTURECAR 1 256\n\
        165 (10590,8734,256) FUTUREPED 0 0\n\
        166 (10600,8734,256) FUTUREPED 0 0\n\
        280 (0,0,0) PEDCAR_TRIG 1500 165 162\n-1\n";

    #[test]
    fn a_pedcar_trig_starts_disabled_and_fires_once_enabled_with_its_man_in_its_car() {
        let mut v = vm(&format!(
            "{PEDCAR_DECLS}0 PARKED_ON 162 0 0 0 0\n1 PED_ON 165 0 0 0 0\n\
             2 SURVIVE 0 0 0 6 0\n3 ENABLE 280 0 0 0 0\n4 DONOWT 0 0 0 0 0\n\
             1500 DISABLE 280 0 0 0 0\n1501 SURVIVE 0 -1 0 1000 0\n-1\n"
        ));
        assert_eq!(v.triggers[0].kind, TYPE_PEDCAR_TRIG);
        assert_eq!(v.triggers[0].line, 1500);
        assert_eq!(v.triggers[0].arg, 165);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        let mut w = Fake {
            block: Some((10, 10)),
            spawns_peds: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 3);
        assert_eq!(on(&v), (2, "SURVIVE"));
        // He sits in car 162 while it is disabled: nothing.
        w.boards.push((0, 9001, 7000));
        frames(&mut v, &mut w, 2);
        assert_eq!(v.seated_drivers, BTreeMap::from([(165, 7000)]));
        assert!(jobs(&v).is_empty());
        // Enabled with him already in it: it fires on the next scan, and
        // its line disables it.
        while on(&v).0 != 4 {
            frames(&mut v, &mut w, 1);
        }
        frames(&mut v, &mut w, 2);
        assert_eq!(jobs(&v), vec![(4, 1501, "SURVIVE")]);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
    }

    #[test]
    fn a_pedcar_trig_wants_its_own_man_in_its_own_car_and_rearms_on_minus_one() {
        let script = |boards: &[(usize, u64, u64)]| {
            let mut v = vm(&format!(
                "{PEDCAR_DECLS}0 PARKED_ON 162 0 0 0 0\n1 PARKED_ON 163 0 0 0 0\n\
                 2 PED_ON 165 0 0 0 0\n3 PED_ON 166 0 0 0 0\n4 ENABLE 280 0 0 0 0\n\
                 5 DONOWT 0 0 0 0 0\n1500 SURVIVE 0 -1 0 4 0\n-1\n"
            ));
            let mut w = Fake {
                block: Some((10, 10)),
                spawns_peds: true,
                ..Fake::default()
            };
            frames(&mut v, &mut w, 6);
            assert_eq!(on(&v), (5, "DONOWT"));
            assert_eq!(v.triggers[0].state, TriggerState::Armed);
            w.boards.extend_from_slice(boards);
            frames(&mut v, &mut w, 1);
            (v, w)
        };
        // 165 is 9001 and 166 is 9002; 162 is 7000 and 163 is 7001. The
        // other man in its car, or its man in the other car: nothing.
        for boards in [[(0, 9002, 7000)], [(0, 9001, 7001)]] {
            let (mut v, mut w) = script(&boards);
            frames(&mut v, &mut w, 8);
            assert!(jobs(&v).is_empty(), "{boards:?}");
            assert_eq!(v.triggers[0].state, TriggerState::Armed);
        }
        // Its man in its car: it fires the frame he is seated. Its line's
        // -1 puts it back, and as he still sits there, it fires again.
        let (mut v, mut w) = script(&[(0, 9001, 7000)]);
        assert_eq!(jobs(&v), vec![(4, 1500, "SURVIVE")]);
        assert_eq!(v.triggers[0].state, TriggerState::Started);
        for _ in 0..10 {
            if v.triggers[0].state == TriggerState::Armed {
                break;
            }
            frames(&mut v, &mut w, 1);
        }
        assert!(jobs(&v).is_empty());
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        frames(&mut v, &mut w, 1);
        assert_eq!(jobs(&v), vec![(4, 1500, "SURVIVE")]);
        // Its car gone: the seat is gone, and it waits.
        w.made.remove(0);
        frames(&mut v, &mut w, 8);
        assert!(jobs(&v).is_empty());
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
    }

    #[test]
    fn a_pedcar_trig_ends_its_set_killtrig_process_when_it_fires() {
        let mut v = vm(&format!(
            "{PEDCAR_DECLS}0 PARKED_ON 162 0 0 0 0\n1 PED_ON 165 0 0 0 0\n\
             2 KICKSTART 100 0 0 -1 -1\n3 SET_KILLTRIG 280 0 0 2 1\n\
             4 ENABLE 280 0 0 0 0\n5 DONOWT 0 0 0 0 0\n\
             100 DONOWT 0 0 0 0 0\n1500 DISABLE 280 -1 0 0 100\n-1\n"
        ));
        let mut w = Fake {
            block: Some((10, 10)),
            spawns_peds: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 6);
        assert!(v.procs[4].in_use);
        w.boards.push((0, 9001, 7000));
        frames(&mut v, &mut w, 2);
        assert_eq!(w.paid, [100]);
        assert!(!v.procs[4].in_use);
    }

    /// [103]'s `1020 (0,0,0) CARWAIT_TRIG 3920 950` on convoy car
    /// `950 (13,98,4) FUTURECAR 58 0`.
    const CARWAIT_DECLS: &str = "950 (13,98,4) FUTURECAR 58 0\n\
        1020 (0,0,0) CARWAIT_TRIG 3920 950\n-1\n";

    #[test]
    fn a_carwait_trig_waits_for_enable_then_fires_after_its_car_stands_still_on_screen_65_frames() {
        let mut v = vm(&format!(
            "{CARWAIT_DECLS}0 PARKED_ON 950 0 0 0 0\n1 SURVIVE 0 0 0 100 0\n\
             2 ENABLE 1020 0 0 0 0\n3 DONOWT 0 0 0 0 0\n\
             3920 DISABLE 1020 0 0 0 0\n3921 SURVIVE 0 -1 0 1000 0\n-1\n"
        ));
        assert_eq!(v.triggers[0].kind, TYPE_CARWAIT_TRIG);
        assert_eq!(v.triggers[0].arg, 950);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        // He stands a block south of it: the parked car is in his view.
        let mut w = Fake {
            block: Some((13, 99)),
            ..Fake::default()
        };
        // Parked still on screen for 100 frames before the ENABLE: nothing
        // (DOSBox-X).
        let mut n = 0;
        while v.triggers[0].state == TriggerState::Disabled {
            frames(&mut v, &mut w, 1);
            n += 1;
            assert!(n < 200);
        }
        assert!(n > 100);
        assert!(jobs(&v).is_empty());
        // Moving: no count.
        w.moving = vec![7000];
        frames(&mut v, &mut w, 30);
        assert!(jobs(&v).is_empty());
        // Still for 64 frames: nothing; on the 65th it fires, and its line
        // disables it.
        w.moving.clear();
        frames(&mut v, &mut w, 64);
        assert!(jobs(&v).is_empty());
        frames(&mut v, &mut w, 1);
        assert!(!jobs(&v).is_empty());
        frames(&mut v, &mut w, 1);
        assert_eq!(jobs(&v), vec![(4, 3921, "SURVIVE")]);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
    }

    #[test]
    fn a_carwait_trig_counts_only_while_its_car_is_on_screen_and_not_his_and_rearms_on_minus_one() {
        let mut v = vm(&format!(
            "{CARWAIT_DECLS}0 PARKED_ON 950 0 0 0 0\n1 ENABLE 1020 0 0 0 0\n\
             2 DONOWT 0 0 0 0 0\n3920 SURVIVE 0 -1 0 3 0\n-1\n"
        ));
        // 27 blocks east of it: off screen.
        let mut w = Fake {
            block: Some((40, 98)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 200);
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        assert!(jobs(&v).is_empty());
        // Beside it, at its wheel: nothing.
        w.block = Some((13, 99));
        w.driving = Some(7000);
        frames(&mut v, &mut w, 100);
        assert!(jobs(&v).is_empty());
        // Out of it: the count starts from nothing.
        w.driving = None;
        frames(&mut v, &mut w, 64);
        assert!(jobs(&v).is_empty());
        frames(&mut v, &mut w, 1);
        assert!(!jobs(&v).is_empty());
        assert_eq!(v.triggers[0].state, TriggerState::Started);
        // Its line ends on -1, which puts it back; the count starts again.
        frames(&mut v, &mut w, 10);
        assert!(jobs(&v).is_empty());
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
    }

    #[test]
    fn a_carwait_trig_whose_car_is_unmade_never_fires() {
        let mut v = vm(&format!(
            "{CARWAIT_DECLS}0 ENABLE 1020 0 0 0 0\n1 DONOWT 0 0 0 0 0\n\
             3920 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake {
            block: Some((13, 99)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 200);
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        assert!(jobs(&v).is_empty());
    }

    /// [202]'s `23610 (0,0,0) CARSTUCK_TRIG 280 175` on the courier's car
    /// `175 (110,101,4) FUTURECAR 70 256`; its line opens by `DISABLE`-ing
    /// it, as `280 DISABLE 23610`.
    const CARSTUCK_DECLS: &str = "175 (110,101,4) FUTURECAR 70 256\n\
        23610 (0,0,0) CARSTUCK_TRIG 280 175\n-1\n";

    #[test]
    fn a_carstuck_trig_waits_for_enable_then_fires_after_its_car_stands_still_off_the_road_65_frames()
     {
        let mut v = vm(&format!(
            "{CARSTUCK_DECLS}0 PARKED_ON 175 0 0 0 0\n1 SURVIVE 0 0 0 100 0\n\
             2 ENABLE 23610 0 0 0 0\n3 DONOWT 0 0 0 0 0\n\
             280 DISABLE 23610 0 0 0 0\n281 SURVIVE 0 -1 0 1000 0\n-1\n"
        ));
        assert_eq!(v.triggers[0].kind, TYPE_CARSTUCK_TRIG);
        assert_eq!(v.triggers[0].arg, 175);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        // He stands a block south of it, off the road: in his view.
        let mut w = Fake {
            block: Some((110, 102)),
            ..Fake::default()
        };
        // Still off the road for 100 frames before the ENABLE: nothing
        // (DOSBox-X: never ENABLEd, it has no car).
        let mut n = 0;
        while v.triggers[0].state == TriggerState::Disabled {
            frames(&mut v, &mut w, 1);
            n += 1;
            assert!(n < 200);
        }
        assert!(n > 100);
        assert!(jobs(&v).is_empty());
        // Moving: no count.
        w.moving = vec![7000];
        frames(&mut v, &mut w, 30);
        assert!(jobs(&v).is_empty());
        // Still for 64 frames: nothing; on the 65th it fires, and its line
        // disables it.
        w.moving.clear();
        frames(&mut v, &mut w, 64);
        assert!(jobs(&v).is_empty());
        frames(&mut v, &mut w, 1);
        assert!(!jobs(&v).is_empty());
        frames(&mut v, &mut w, 1);
        assert_eq!(jobs(&v), vec![(4, 281, "SURVIVE")]);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
    }

    #[test]
    fn a_carstuck_trig_never_counts_a_still_car_on_the_road_and_restarts_its_count_there() {
        let mut v = vm(&format!(
            "{CARSTUCK_DECLS}0 PARKED_ON 175 0 0 0 0\n1 ENABLE 23610 0 0 0 0\n\
             2 DONOWT 0 0 0 0 0\n280 SURVIVE 0 -1 0 3 0\n-1\n"
        ));
        let mut w = Fake {
            block: Some((110, 102)),
            on_road: vec![7000],
            ..Fake::default()
        };
        // Still on the road, on screen: nothing (DOSBox-X).
        frames(&mut v, &mut w, 300);
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        assert!(jobs(&v).is_empty());
        // Off it for 60 frames, back on for one: the count starts again.
        w.on_road.clear();
        frames(&mut v, &mut w, 60);
        w.on_road = vec![7000];
        frames(&mut v, &mut w, 1);
        w.on_road.clear();
        frames(&mut v, &mut w, 64);
        assert!(jobs(&v).is_empty());
        frames(&mut v, &mut w, 1);
        assert!(!jobs(&v).is_empty());
        assert_eq!(v.triggers[0].state, TriggerState::Started);
    }

    #[test]
    fn a_carstuck_trig_counts_only_while_its_car_is_on_screen_and_not_his() {
        let mut v = vm(&format!(
            "{CARSTUCK_DECLS}0 PARKED_ON 175 0 0 0 0\n1 ENABLE 23610 0 0 0 0\n\
             2 DONOWT 0 0 0 0 0\n280 DONOWT 0 0 0 0 0\n-1\n"
        ));
        // 27 blocks east of it: off screen.
        let mut w = Fake {
            block: Some((137, 101)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 200);
        assert!(jobs(&v).is_empty());
        // Beside it, at its wheel: nothing.
        w.block = Some((110, 102));
        w.driving = Some(7000);
        frames(&mut v, &mut w, 100);
        assert!(jobs(&v).is_empty());
        // Out of it: it fires on the 65th frame.
        w.driving = None;
        frames(&mut v, &mut w, 64);
        assert!(jobs(&v).is_empty());
        frames(&mut v, &mut w, 1);
        assert!(!jobs(&v).is_empty());
    }

    #[test]
    fn set_killtrig_on_a_carstuck_trig_ends_the_linked_process() {
        let mut v = vm(&format!(
            "{CARSTUCK_DECLS}0 PARKED_ON 175 0 0 0 0\n1 KICKSTART 100 0 0 -1 -1\n\
             2 SET_KILLTRIG 23610 0 0 1 1\n3 ENABLE 23610 0 0 0 0\n4 DONOWT 0 0 0 0 0\n\
             100 DONOWT 0 0 0 0 0\n280 DISABLE 23610 -1 0 0 100\n-1\n"
        ));
        let mut w = Fake {
            block: Some((110, 102)),
            moving: vec![7000],
            ..Fake::default()
        };
        frames(&mut v, &mut w, 5);
        assert_eq!(on(&v), (4, "DONOWT"));
        assert!(v.procs[4].in_use);
        w.moving.clear();
        frames(&mut v, &mut w, 66);
        assert_eq!(w.paid, [100]);
        assert!(!v.procs[4].in_use);
    }

    /// [102]'s `3350 (0,0,0) CARBOMB_TRIG 162 1445` on the car he steals,
    /// `162 (165,134,4) FUTURECAR 1 256`, and another car, 163, beside him.
    const CARBOMB_TRIG_DECLS: &str = "162 (165,134,4) FUTURECAR 1 256\n\
        163 (10,10,4) FUTURECAR 1 0\n3350 (0,0,0) CARBOMB_TRIG 162 1445\n-1\n";

    #[test]
    fn a_carbomb_trig_starts_disarmed_so_a_bombed_car_does_nothing_until_enable() {
        let mut v = vm(&format!(
            "{CARBOMB_TRIG_DECLS}0 PARKED_ON 162 0 0 0 0\n1 DONOWT 0 0 0 0 0\n\
             1445 SURVIVE 0 0 0 1000 0\n-1\n"
        ));
        // Its line is its second number, and it keeps its car's label.
        assert_eq!(v.triggers[0].kind, TYPE_CARBOMB_TRIG);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        assert_eq!(v.triggers[0].line, 1445);
        assert_eq!(v.triggers[0].arg, 162);
        let mut w = Fake {
            block: Some((165, 134)),
            driving: Some(7000),
            bombs: vec![(7000, 1)],
            ..Fake::default()
        };
        frames(&mut v, &mut w, 20);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        assert!(jobs(&v).is_empty());
    }

    #[test]
    fn an_enabled_carbomb_trig_starts_its_line_when_he_drives_its_car_with_a_bomb_in_it() {
        let mut v = vm(&format!(
            "{CARBOMB_TRIG_DECLS}0 PARKED_ON 162 0 0 0 0\n1 ENABLE 3350 0 0 0 0\n\
             2 DONOWT 0 0 0 0 0\n1445 DISABLE 3350 1446 0 0 0\n\
             1446 SURVIVE 0 0 0 1000 0\n-1\n"
        ));
        // At its wheel, no bomb yet: nothing.
        let mut w = Fake {
            block: Some((40, 40)),
            driving: Some(7000),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 10);
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        assert!(jobs(&v).is_empty());
        // A bomb in it, but he is on foot beside it: nothing.
        w.bombs.push((7000, 1));
        w.driving = None;
        frames(&mut v, &mut w, 10);
        assert!(jobs(&v).is_empty());
        // Back at its wheel, far from its place: its line starts at once,
        // and that line's own DISABLE, run the same frame, leaves it off.
        w.driving = Some(7000);
        frames(&mut v, &mut w, 1);
        assert_eq!(jobs(&v), vec![(4, 1446, "SURVIVE")]);
        frames(&mut v, &mut w, 20);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        let fired = v.log.iter().filter(|l| l.contains("starts line 1445"));
        assert_eq!(fired.count(), 1);
    }

    #[test]
    fn a_carbomb_trig_ignores_a_bomb_in_another_car_and_a_disarmed_one() {
        let mut v = vm(&format!(
            "{CARBOMB_TRIG_DECLS}0 PARKED_ON 162 0 0 0 0\n1 PARKED_ON 163 0 0 0 0\n\
             2 ENABLE 3350 0 0 0 0\n3 DONOWT 0 0 0 0 0\n\
             1445 SURVIVE 0 0 0 1000 0\n-1\n"
        ));
        // He drives the other car, which has a bomb in it.
        let mut w = Fake {
            block: Some((10, 10)),
            driving: Some(7001),
            bombs: vec![(7001, 1)],
            ..Fake::default()
        };
        frames(&mut v, &mut w, 10);
        assert!(jobs(&v).is_empty());
        // Its own car, its bomb taken out (`SETBOMB` kind 0): nothing.
        w.bombs.extend([(7000, 2), (7000, 0)]);
        w.driving = Some(7000);
        frames(&mut v, &mut w, 10);
        assert!(jobs(&v).is_empty());
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
    }

    #[test]
    fn a_carbomb_trig_on_a_dummy_fires_for_the_car_get_car_info_binds() {
        // [202]'s `8432 GET_CAR_INFO 209 0 0 20912 0`, `8433 ENABLE 20914`
        // with `20914 (0,0,0) CARBOMB_TRIG 20912 8440` on `DUMMY` 20912.
        let mut v = vm("2 1 (6,9,4) PLAYER 1 0\n20912 (0,0,0) DUMMY 0 0\n\
            20914 (0,0,0) CARBOMB_TRIG 20912 8440\n-1\n\
            0 GET_CAR_INFO 2 1 1 20912 0\n1 ENABLE 20914 0 0 0 0\n2 DONOWT 0 0 0 0 0\n\
            8440 DISABLE 20914 8441 0 0 0\n8441 SURVIVE 0 0 0 1000 0\n-1\n");
        let mut w = Fake {
            block: Some((10, 10)),
            driving: Some(72),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 3);
        assert_eq!(on(&v), (2, "DONOWT"));
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        // The bomb shop fits it a bomb.
        w.bombs.push((72, 1));
        frames(&mut v, &mut w, 1);
        assert_eq!(jobs(&v), vec![(4, 8441, "SURVIVE")]);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
    }

    /// [102]'s Fu Ming job: `133 (229,75,4) MOVING_TRIG_HIRED 131 1` on
    /// his car `131 (32,124,4) FUTURECAR 66 768`.
    const MOVING_TRIG_HIRED_DECLS: &str = "131 (32,124,4) FUTURECAR 66 768\n\
        133 (229,75,4) MOVING_TRIG_HIRED 131 1\n-1\n";

    #[test]
    fn a_moving_trig_hired_has_no_car_until_enable_so_one_never_enabled_never_fires() {
        let mut v = vm(&format!(
            "{MOVING_TRIG_HIRED_DECLS}0 PARKED_ON 131 0 0 0 0\n1 DONOWT 0 0 0 0 0\n-1\n"
        ));
        // Armed at load, with no car (+8 is -1) and its car's label kept
        // (DOSBox-X).
        assert_eq!(v.triggers[0].kind, TYPE_MOVING_TRIG_HIRED);
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        assert_eq!(v.triggers[0].line, -1);
        assert_eq!(v.triggers[0].arg, 131);
        // He stands beside the car: nothing.
        let mut w = Fake {
            block: Some((33, 124)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 50);
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        assert!(jobs(&v).is_empty());
        assert!(w.cars_sent.is_empty());
    }

    #[test]
    fn an_enabled_moving_trig_hired_fires_once_when_he_comes_within_its_radius_of_its_car() {
        let mut v = vm(&format!(
            "{MOVING_TRIG_HIRED_DECLS}0 PARKED_ON 131 0 0 0 0\n1 ENABLE 133 0 0 0 0\n\
             2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        // Two blocks from the car: out of reach. Its own place, (229,75),
        // plays no part.
        let mut w = Fake {
            block: Some((34, 124)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 5);
        assert_eq!(v.triggers[0].line, 131, "ENABLE gave it its car");
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        // The car drives off; he is a block from where it is now: it fires,
        // starts no line and sends the car nowhere (DOSBox-X).
        w.made[0].at = ((35 * 64 + 32) << 16, (125 * 64 + 32) << 16);
        frames(&mut v, &mut w, 1);
        assert_eq!(v.triggers[0].state, TriggerState::Started);
        assert!(jobs(&v).is_empty());
        assert!(w.cars_sent.is_empty());
        // Spent: it never fires again by itself.
        frames(&mut v, &mut w, 50);
        assert_eq!(v.triggers[0].state, TriggerState::Started);
    }

    #[test]
    fn a_moving_trig_hired_waits_while_he_drives_its_car_and_enable_rearms_it() {
        let mut v = vm(&format!(
            "{MOVING_TRIG_HIRED_DECLS}0 PARKED_ON 131 0 0 0 0\n1 ENABLE 133 0 0 0 0\n\
             2 SURVIVE 0 0 0 30 0\n3 ENABLE 133 0 0 0 0\n4 DONOWT 0 0 0 0 0\n-1\n"
        ));
        // At its wheel: nothing.
        let mut w = Fake {
            block: Some((32, 124)),
            driving: Some(7000),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 10);
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        // Out of it, beside it: it fires.
        w.driving = None;
        frames(&mut v, &mut w, 1);
        assert_eq!(v.triggers[0].state, TriggerState::Started);
        // The second ENABLE puts it back, and it fires again.
        let mut n = 0;
        while on(&v) != (4, "DONOWT") {
            frames(&mut v, &mut w, 1);
            n += 1;
            assert!(n < 100, "the second ENABLE never ran");
        }
        frames(&mut v, &mut w, 1);
        assert_eq!(v.triggers[0].state, TriggerState::Started);
        let fired = v.log.iter().filter(|l| l.contains("comes near car 131"));
        assert_eq!(fired.count(), 2);
        assert!(w.cars_sent.is_empty());
    }

    #[test]
    fn enabling_a_moving_trig_hired_before_its_car_is_made_gives_it_none() {
        let mut v = vm(&format!(
            "{MOVING_TRIG_HIRED_DECLS}0 ENABLE 133 0 0 0 0\n1 PARKED_ON 131 0 0 0 0\n\
             2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake {
            block: Some((32, 124)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 20);
        assert_eq!(v.triggers[0].line, -1);
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
    }

    /// [103]'s first TV van: `1770 (0,0,0) MOVING_TRIG 1730 1 4` on
    /// `1730 (20,103,4) FUTURECAR 45 256`.
    const MOVING_TRIG_DECLS: &str = "1730 (20,103,4) FUTURECAR 45 256\n\
        1770 (0,0,0) MOVING_TRIG 1730 1 4\n-1\n";

    #[test]
    fn a_stock_moving_trig_is_armed_with_no_car_and_never_fires_beside_its_van() {
        // As the job does: the van is made and driven, and the trigger is
        // never `ENABLE`d (DOSBox-X, docs/M6B_PROBES.md, MOVING_TRIG).
        let mut v = vm(&format!(
            "{MOVING_TRIG_DECLS}0 CAR_ON 1730 0 0 0 0\n1 DUMMYON 1730 0 0 0 0\n\
             2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        assert_eq!(v.triggers[0].kind, TYPE_MOVING_TRIG);
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        assert_eq!(v.triggers[0].line, -1);
        assert_eq!(v.triggers[0].arg, 1730);
        assert_eq!(v.triggers[0].radius, 1);
        let mut w = Fake {
            block: Some((21, 103)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 50);
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        assert!(jobs(&v).is_empty());
        assert!(w.cars_sent.is_empty());
        assert!(!v.log.iter().any(|l| l.contains("comes near car")));
    }

    #[test]
    fn an_enabled_moving_trig_fires_once_near_its_car_and_starts_no_line() {
        // Its third number is not a line (DOSBox-X: `mt6_line`).
        let mut v = vm(&format!(
            "{MOVING_TRIG_DECLS}0 CAR_ON 1730 0 0 0 0\n1 ENABLE 1770 0 0 0 0\n\
             2 DONOWT 0 0 0 0 0\n4 ARROW_OFF 0 -1 0 0 10000\n-1\n"
        ));
        let mut w = Fake {
            block: Some((23, 103)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 5);
        assert_eq!(v.triggers[0].line, 1730, "ENABLE gave it its car");
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        w.block = Some((21, 104));
        frames(&mut v, &mut w, 1);
        assert_eq!(v.triggers[0].state, TriggerState::Started);
        frames(&mut v, &mut w, 50);
        assert_eq!(v.triggers[0].state, TriggerState::Started);
        assert!(jobs(&v).is_empty());
        assert!(w.cars_sent.is_empty());
        let fired = v.log.iter().filter(|l| l.contains("comes near car 1730"));
        assert_eq!(fired.count(), 1);
    }

    #[test]
    fn a_disabled_moving_trig_does_not_fire() {
        let mut v = vm(&format!(
            "{MOVING_TRIG_DECLS}0 CAR_ON 1730 0 0 0 0\n1 ENABLE 1770 0 0 0 0\n\
             2 DISABLE 1770 0 0 0 0\n3 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake {
            block: Some((23, 103)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 5);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        w.block = Some((20, 103));
        frames(&mut v, &mut w, 20);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
    }

    #[test]
    fn set_killtrig_on_a_carwait_trig_ends_the_linked_process() {
        let mut v = vm(&format!(
            "{CARWAIT_DECLS}0 PARKED_ON 950 0 0 0 0\n1 KICKSTART 100 0 0 -1 -1\n\
             2 SET_KILLTRIG 1020 0 0 1 1\n3 ENABLE 1020 0 0 0 0\n4 DONOWT 0 0 0 0 0\n\
             100 DONOWT 0 0 0 0 0\n3920 DISABLE 1020 -1 0 0 100\n-1\n"
        ));
        let mut w = Fake {
            block: Some((13, 99)),
            moving: vec![7000],
            ..Fake::default()
        };
        frames(&mut v, &mut w, 5);
        assert_eq!(on(&v), (4, "DONOWT"));
        assert!(v.procs[4].in_use);
        w.moving.clear();
        frames(&mut v, &mut w, 65);
        assert_eq!(w.paid, [100]);
        assert!(!v.procs[4].in_use);
    }

    #[test]
    fn set_killtrig_on_a_gun_screen_trig_ends_the_linked_process() {
        let mut v = vm(&format!(
            "{GUN_SCREEN_DECLS}0 PED_ON 980 0 0 0 0\n1 KICKSTART 100 0 0 -1 -1\n\
             2 SET_KILLTRIG 1010 0 0 1 1\n3 ENABLE 1010 0 0 0 0\n4 DONOWT 0 0 0 0 0\n\
             100 DONOWT 0 0 0 0 0\n3910 DISABLE 1010 -1 0 0 100\n-1\n"
        ));
        let mut w = Fake {
            block: Some((28, 112)),
            spawns_peds: true,
            ped: gun_screen_man(0),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 5);
        assert_eq!(on(&v), (4, "DONOWT"));
        assert!(v.procs[4].in_use);
        w.fired = true;
        frames(&mut v, &mut w, 1);
        assert_eq!(w.paid, [100]);
        assert!(!v.procs[4].in_use);
    }

    /// [202]'s model car frenzy, cut down: `START_MODEL` with p5 cars,
    /// `DO_MODEL` on it, and the end each way.
    fn model_vm(cars: i32, target: i32) -> Vm {
        vm(&format!(
            "{CAR_189}0 PARKED_ON 189 0 0 0 0
             1 START_MODEL 5 2 20 -1 {cars}
2 DO_MODEL 1 10 30 {target} 0
             10 RETURN_CONTROL 1 11 0 0 100
11 DONOWT 0 0 0 0 0
             20 DONOWT 0 0 0 0 0
             30 RETURN_CONTROL 1 31 0 0 7
31 DONOWT 0 0 0 0 0
-1
"
        ))
    }

    #[test]
    fn start_model_waits_until_he_drives_spends_a_car_and_takes_p2_unpaid() {
        let mut v = model_vm(3, -1);
        let mut w = Fake::default();
        frames(&mut v, &mut w, 4);
        assert_eq!(on(&v), (1, "START_MODEL"), "on foot it waits");
        w.model_ready = true;
        frames(&mut v, &mut w, 2);
        assert_eq!(on(&v), (2, "DO_MODEL"));
        assert_eq!(w.model_starts, 1);
        assert_eq!(v.cmds[v.cmd_index(1)].p[4], 2, "a car spent");
        assert!(w.paid.is_empty());
        frames(&mut v, &mut w, 10);
        assert_eq!(on(&v), (2, "DO_MODEL"), "it waits while the car is out");
    }

    #[test]
    fn start_model_with_no_cars_takes_p3() {
        let mut v = model_vm(0, -1);
        let mut w = Fake {
            model_ready: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 3);
        assert_eq!(on(&v), (20, "DONOWT"));
        assert_eq!(w.model_starts, 0);
    }

    #[test]
    fn do_model_hands_out_each_car_then_takes_p3_and_return_control_pays_p2() {
        // DOSBox-X: three cars, each blown up; after the last DO_MODEL takes
        // p3 and RETURN_CONTROL p2, paying.
        let mut v = model_vm(2, -1);
        let mut w = Fake {
            model_ready: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 4);
        assert_eq!(w.model_starts, 1);
        w.model = Some(ModelState::Dead);
        frames(&mut v, &mut w, 1);
        assert_eq!(w.model_starts, 2, "the second car");
        assert_eq!(v.cmds[v.cmd_index(1)].p[4], 0);
        assert_eq!(on(&v), (2, "DO_MODEL"));
        w.model = Some(ModelState::Dead);
        frames(&mut v, &mut w, 3);
        assert_eq!(w.model_starts, 2, "none left");
        assert_eq!(on(&v), (31, "DONOWT"));
        assert_eq!(w.model_returns, 1);
        assert_eq!(w.paid, vec![7]);
    }

    #[test]
    fn do_model_takes_p3_at_once_when_he_gets_out_of_the_model_car() {
        // DOSBox-X: Enter with a car still left ends the session.
        let mut v = model_vm(3, -1);
        let mut w = Fake {
            model_ready: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 4);
        w.model = Some(ModelState::Cancel);
        frames(&mut v, &mut w, 3);
        assert_eq!(w.model_starts, 1);
        assert_eq!(on(&v), (31, "DONOWT"));
        assert_eq!(w.model_returns, 1);
    }

    #[test]
    fn do_model_takes_p2_some_100_frames_after_its_target_is_wrecked() {
        // [2]'s `17130 DO_MODEL 17120 17265 0 579 2000`.
        let mut v = model_vm(3, 189);
        let mut w = Fake {
            model_ready: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 4);
        w.made[0].health = 0;
        frames(&mut v, &mut w, 100);
        assert_eq!(on(&v), (2, "DO_MODEL"));
        frames(&mut v, &mut w, 3);
        assert_eq!(on(&v), (11, "DONOWT"));
        assert_eq!(w.paid, vec![100]);
        assert_eq!(w.model_returns, 1);
    }

    #[test]
    fn do_model_ends_the_session_and_its_process_when_he_dies() {
        let mut v = model_vm(3, -1);
        let mut w = Fake {
            model_ready: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 4);
        w.health = Some(0);
        frames(&mut v, &mut w, 2);
        assert_eq!(w.model_returns, 1);
        assert!(v.procs[FIRST_SCRIPT_SLOT..].iter().all(|p| !p.in_use));
    }

    #[test]
    fn return_control_with_no_session_pays_and_takes_p2() {
        let mut v = vm("-1
0 RETURN_CONTROL 0 2 1 0 9
1 DONOWT 0 0 0 0 0
2 DONOWT 0 0 0 0 0
-1
");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (2, "DONOWT"));
        assert_eq!(w.paid, vec![9]);
        assert_eq!(w.model_returns, 1);
    }

    #[test]
    fn a_damage_trig_waits_for_enable_then_fires_when_the_car_he_brought_is_wrecked_there() {
        // [103]'s `7620 (4,80,5) DAMAGE_TRIG 23180 1`, `23016 ENABLE 7620`.
        let mut v = vm("7620 (40,80,5) DAMAGE_TRIG 100 1
-1
0 SURVIVE 0 0 0 3 0
             1 ENABLE 7620 0 0 0 0
2 DONOWT 0 0 0 0 0
100 DONOWT 0 0 0 0 0
-1
");
        assert_eq!(v.triggers[0].kind, TYPE_DAMAGE_TRIG);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
        let at = |bx: i32, by: i32| ((bx * 64 + 32) << 16, (by * 64 + 32) << 16);
        let car = |health| FakeCar {
            handle: 9,
            model: 47,
            block: [40, 80, 5],
            turn: 0,
            at: at(40, 80),
            health,
        };
        // Wrecked there before ENABLE: nothing.
        let mut w = Fake {
            block: Some((40, 80)),
            driving: Some(9),
            made: vec![car(0)],
            ..Fake::default()
        };
        frames(&mut v, &mut w, 3);
        assert!(jobs(&v).is_empty());
        // Armed, a car wrecked there that he is not driving: nothing.
        w.driving = None;
        frames(&mut v, &mut w, 4);
        assert_eq!(on(&v), (2, "DONOWT"));
        frames(&mut v, &mut w, 3);
        assert!(jobs(&v).is_empty());
        // He drives his car in, it leaves the square, comes back and is wrecked.
        w.made[0] = car(100);
        w.driving = Some(9);
        frames(&mut v, &mut w, 2);
        assert_eq!(v.damage_latch.get(&0), Some(&9));
        w.made[0].at = at(43, 80);
        w.block = Some((43, 80));
        frames(&mut v, &mut w, 1);
        assert!(v.damage_latch.is_empty(), "out of the square, let go");
        w.made[0].at = at(41, 81);
        w.block = Some((41, 81));
        frames(&mut v, &mut w, 1);
        // He is out of it (back in his own car), the wreck in the square.
        w.made[0].health = 0;
        w.driving = Some(8);
        w.block = Some((60, 60));
        frames(&mut v, &mut w, 2);
        assert_eq!(jobs(&v), vec![(4, 100, "DONOWT")]);
        assert!(v.damage_latch.is_empty());
    }

    #[test]
    fn change_block_and_change_type_edit_the_block_info_pay_and_take_p2() {
        // [102]'s hole in the roof (`5710 CHANGE_TYPE 223`, `5720
        // CHANGE_BLOCK 229`) and [202]'s `630 CHANGE_TYPE 7980 -1 -1 0 0`.
        // The file's z counts down from the top: z 3 is layer 2.
        let mut v = vm(
            "223 (187,182,3) BLOCK_INFO 4 0\n229 (187,182,2) BLOCK_INFO 0 0\n\
             230 (237,140,4) BLOCK_INFO 131120 0\n231 (237,140,4) BLOCK_INFO 2 100\n-1\n\
             0 CHANGE_TYPE 223 0 0 0 0\n1 CHANGE_BLOCK 229 0 0 0 10\n\
             2 CHANGE_BLOCK 230 0 0 0 0\n3 CHANGE_TYPE 231 -1 -1 0 0\n-1\n",
        );
        let mut w = Fake::default();
        frames(&mut v, &mut w, 4);
        assert_eq!(
            w.map_edits,
            [
                "(187,182,2) face 4 tile 0",
                "(187,182,3) type 0x0",
                "(237,140,1) type 0x20030",
                "(237,140,1) face 2 tile 100",
            ]
        );
        assert_eq!(w.paid, vec![10]);
        assert!(v.procs.iter().all(|p| !p.in_use), "p2 of -1 ends it");
        assert!(
            v.log
                .iter()
                .any(|l| l == "mission: block (187,182,3) face 4 tile 0")
        );
        assert!(
            v.log
                .iter()
                .any(|l| l == "mission: block (187,182,2) type 0x0")
        );
    }

    #[test]
    fn change_block_on_a_name_that_is_no_block_info_changes_nothing_and_takes_p2() {
        let mut v = vm("7 (1,2,3) TARGET 0 0\n-1\n\
             0 CHANGE_BLOCK 7 0 0 0 0\n1 CHANGE_TYPE 99 3 1 0 5\n2 DONOWT 0 0 0 0 0\n\
             3 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert!(w.map_edits.is_empty());
        assert_eq!(w.paid, vec![5]);
        assert_eq!(on(&v), (3, "DONOWT"));
    }

    #[test]
    fn the_three_explosions_blow_up_a_face_of_the_declared_block_pay_and_take_p2() {
        // [1]'s bank (`1077 PLAIN_EXPL_BUILDING 322 0 0 2 0`, `1084 EXPLODE
        // 343 0 0 3 0`) and [102]'s bridge (`5705 EXPL_NO_FIRE 218`, a
        // TARGET). Only EXPLODE leaves rubble; the face is p4's low 2 bits.
        let mut v = vm("322 (181,38,3) DUMMY 0 2\n343 (183,38,3) DUMMY 0 3\n\
             218 (187,182,3) TARGET 0 0\n-1\n\
             0 PLAIN_EXPL_BUILDING 322 0 0 2 0\n1 EXPLODE 343 0 0 3 2000\n\
             2 EXPL_NO_FIRE 218 0 0 5 0\n3 PLAIN_EXPL_BUILDING 322 -1 -1 1 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 4);
        assert_eq!(
            w.map_edits,
            [
                "(181,38) face 2 blast",
                "(183,38) face 3 blast rubble",
                "(187,182) face 1 blast",
                "(181,38) face 1 blast",
            ]
        );
        assert_eq!(w.paid, vec![2000]);
        assert!(v.procs.iter().all(|p| !p.in_use), "p2 of -1 ends it");
        assert!(
            v.log
                .iter()
                .any(|l| l == "mission: block (183,38) face 3 exploded")
        );
    }

    #[test]
    fn an_explosion_at_a_name_that_is_no_declaration_does_nothing_and_takes_p2() {
        let mut v = vm("7 (1,2,3) DUMMY 0 0\n-1\n\
             0 EXPLODE 99 2 0 0 5\n1 DONOWT 0 0 0 0 0\n2 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert!(w.map_edits.is_empty());
        assert_eq!(w.paid, vec![5]);
        assert_eq!(on(&v), (2, "DONOWT"));
    }

    #[test]
    fn kill_ped_takes_the_made_ped_away_pays_and_he_counts_as_gone() {
        // [202]'s `2595 KILL_PED 492 2600 -1 0 0` takes p2; [2]'s
        // `8422 KILL_PED 352 -1 -1 0 0` ends the process. A second one on
        // the same ped finds him gone and takes nothing more.
        let mut v = vm("252 (8224,9056,256) FUTUREPED 0 512\n-1\n\
             0 PED_ON 252 0 0 0 0\n1 ARROWPED 252 0 0 0 0\n2 KILL_PED 252 4 0 0 700\n\
             3 DONOWT 0 0 0 0 0\n4 IS_GOAL_DEAD 252 5 3 0 0\n5 KILL_PED 252 -1 0 0 0\n\
             6 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake {
            spawns_peds: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        assert!(v.arrow.is_some(), "ARROWPED follows him");
        frames(&mut v, &mut w, 4);
        assert_eq!(w.removed, vec![9001], "taken away once");
        assert_eq!(w.paid, vec![700]);
        assert!(v.arrow.is_none(), "the arrow on him goes out");
        assert_eq!(v.decls[0].handle, -1);
        assert!(v.temporary_peds.is_empty());
        assert!(
            v.procs.iter().all(|p| !p.in_use),
            "IS_GOAL_DEAD paid; p2 of -1 ends it"
        );
        assert!(
            v.log
                .iter()
                .any(|l| l == "mission: pedestrian 252 taken away")
        );
    }

    #[test]
    fn kill_ped_leaves_an_unmade_or_dead_ped_alone_and_takes_p2() {
        let script = "252 (8224,9056,256) FUTUREPED 0 512\n-1\n\
             0 KILL_PED 252 2 1 0 5\n1 DONOWT 0 0 0 0 0\n2 PED_ON 252 0 0 0 0\n\
             3 KILL_PED 252 5 1 0 0\n4 DONOWT 0 0 0 0 0\n5 DONOWT 0 0 0 0 0\n-1\n";
        let mut v = vm(script);
        let mut w = Fake {
            spawns_peds: true,
            dead_peds: vec![9001],
            ..Fake::default()
        };
        frames(&mut v, &mut w, 1);
        assert!(w.removed.is_empty(), "nobody made yet");
        assert_eq!(w.paid, vec![5]);
        assert_eq!(on(&v), (2, "PED_ON"));
        frames(&mut v, &mut w, 2);
        assert!(w.removed.is_empty(), "his body stays where it lies");
        assert_eq!(v.decls[0].handle, 0);
        assert_eq!(on(&v), (5, "DONOWT"));
    }

    #[test]
    fn ped_weapon_arms_the_made_ped_pays_p5_and_takes_p2_and_never_p3() {
        // [102]'s `1919 PED_WEAPON 3026 0 0 4 0`; [203] gives -1 for p3. 253
        // is never made; then 252 is, and is armed twice.
        let script = "252 (8224,9056,256) FUTUREPED 0 512\n\
             253 (8300,9056,256) FUTUREPED 0 512\n-1\n\
             0 PED_WEAPON 253 0 -1 2 0\n1 PED_ON 252 0 0 0 0\n\
             2 PED_WEAPON 252 4 -1 4 30\n3 DONOWT 0 0 0 0 0\n\
             4 PED_WEAPON 252 0 -1 3 0\n5 DONOWT 0 0 0 0 0\n-1\n";
        let mut v = vm(script);
        let mut w = Fake {
            spawns_peds: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 10);
        assert_eq!(w.weapons, vec![(9001, 4), (9001, 3)]);
        assert_eq!(w.paid, vec![30]);
        assert_eq!(on(&v), (5, "DONOWT"), "p2 each time, never p3");
        assert!(
            v.log
                .iter()
                .any(|l| l == "mission: pedestrian 252 carries weapon 4")
        );

        // A dead one is left alone, and the script goes on all the same.
        let mut v = vm(script);
        let mut w = Fake {
            spawns_peds: true,
            dead_peds: vec![9001],
            ..Fake::default()
        };
        frames(&mut v, &mut w, 10);
        assert!(w.weapons.is_empty());
        assert_eq!(w.paid, vec![30]);
        assert_eq!(on(&v), (5, "DONOWT"));
    }

    #[test]
    fn ped_sendto_sends_him_and_wait_for_ped_waits_until_he_is_there() {
        // [1]'s jogger: `1251 SET_PED_SPEED 237 0 0 3 0`, `1252 PED_SENDTO
        // 389 0 -1 237 0`, `1254 WAIT_FOR_PED 389 0 -1 237 0`. A block
        // declaration's place is its centre, as for ARROW.
        let mut v = vm("252 (8224,9056,256) FUTUREPED 0 512\n\
             260 (8352,9184,192) TARGET 0 0\n270 (130,141,4) DUMMY 0 0\n-1\n\
             0 PED_ON 252 0 0 0 0\n1 SET_PED_SPEED 252 0 0 3 0\n\
             2 PED_SENDTO 260 0 9 252 0\n3 WAIT_FOR_PED 260 0 9 252 40\n\
             4 PED_SENDTO 270 0 9 252 0\n5 DONOWT 0 0 0 0 0\n9 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake {
            spawns_peds: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 3);
        assert_eq!(w.speeds, vec![(9001, 3)]);
        assert_eq!(w.sent, vec![(9001, [8352, 9184, 192])]);
        frames(&mut v, &mut w, 5);
        assert_eq!(on(&v), (3, "WAIT_FOR_PED"), "not there yet: he waits");
        assert!(w.paid.is_empty());
        w.arrived.push(9001);
        frames(&mut v, &mut w, 2);
        assert_eq!(w.paid, vec![40], "there: pays p5 and takes p2");
        assert_eq!(w.sent[1], (9001, [130 * 64 + 32, 141 * 64 + 32, 256]));
        assert_eq!(on(&v), (5, "DONOWT"));
        assert!(
            v.log
                .iter()
                .any(|l| l == "mission: pedestrian 252 walks to 260")
        );
    }

    #[test]
    fn ped_sendto_and_wait_for_ped_take_p3_for_a_ped_not_made_or_dead() {
        // [203]'s guards walk `402 PED_SENDTO 310 0 -1 470 0` ...
        // `414 WAIT_FOR_PED 340 402 -1 470 0` for good; a dead one's loop
        // ends on p3.
        let mut v = vm("252 (8224,9056,256) FUTUREPED 0 512\n\
             260 (8352,9184,192) TARGET 0 0\n-1\n\
             0 SET_PED_SPEED 252 0 0 4 0\n1 PED_SENDTO 260 0 3 252 0\n2 DONOWT 0 0 0 0 0\n\
             3 PED_ON 252 0 0 0 0\n4 WAIT_FOR_PED 260 0 -1 252 0\n5 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake {
            spawns_peds: true,
            dead_peds: vec![9001],
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        assert!(w.speeds.is_empty(), "nobody made to pace");
        assert!(w.sent.is_empty(), "nobody made to send");
        assert_eq!(on(&v), (3, "PED_ON"), "PED_SENDTO's p3");
        frames(&mut v, &mut w, 2);
        assert!(
            v.procs.iter().all(|p| !p.in_use),
            "dead: WAIT_FOR_PED's p3 of -1 ends it"
        );
    }

    #[test]
    fn parked_on_with_no_car_made_takes_p3_and_waits_on_other_kinds() {
        let mut v = vm(&format!(
            "{CAR_189}0 PARKED_ON 189 0 2 0 30\n1 DONOWT 0 0 0 0 0\n2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake {
            no_room: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (2, "DONOWT"), "p3, unpaid");
        assert!(w.paid.is_empty());
        assert_eq!(v.decls[0].kind, Some(DeclKind::Futurecar), "still to make");
        let mut v = vm("1 1 (10,10,4) TRIGGER 100 0\n-1\n0 PARKED_ON 1 0 0 0 0\n-1\n");
        frames(&mut v, &mut w, 2);
        assert_eq!(on(&v), (0, "PARKED_ON"), "a TRIGGER is no FUTURECAR");
    }

    #[test]
    fn arrow_marks_unspawned_targets_in_their_declared_units() {
        for (declaration, target) in [
            ("(385,703,256) FUTUREPED 0 0", [385, 703, 256]),
            ("(384,704,256) FUTUREPED 0 0", [416, 736, 256]),
            ("(6,11,4) DUMMY 0 0", [416, 736, 256]),
            ("(6,11,4) FUTURECAR 18 256", [416, 736, 256]),
        ] {
            let mut v = vm(&format!(
                "12 {declaration}\n-1\n0 ARROW 12 2 0 0 30\n1 END 0 0 0 0 0\n\
                 2 ARROW -1 3 0 0 10\n3 DONOWT 0 0 0 0 0\n-1\n"
            ));
            let mut w = Fake::default();
            frames(&mut v, &mut w, 1);
            let arrow = v.arrow.unwrap();
            assert_eq!(arrow.follows, Follows::Point);
            assert_eq!(arrow.target, target.map(|p| p << 16));
            assert_eq!(on(&v), (2, "ARROW"));
            frames(&mut v, &mut w, 1);
            assert!(v.arrow.is_none());
            assert_eq!(w.paid, [30, 10]);
        }
    }

    #[test]
    fn arrow_at_mission_tanker_uses_its_position_and_continues() {
        let mut v = vm("230 (159,133,4) FUTURECAR 44 512\n-1\n\
            0 PARKED_ON 230 0 0 0 0\n1 ARROW 230 0 0 0 0\n\
            2 STEAL 230 0 0 0 5000\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        w.made[0].at = (10001 << 16, 8501 << 16);
        frames(&mut v, &mut w, 1);
        let a = v.arrow.unwrap();
        assert_eq!(a.follows, Follows::Point);
        assert_eq!(a.target, [10001 << 16, 8501 << 16, 256 << 16]);
        assert!(a.at.is_some());
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (2, "STEAL"));
        w.made[0].at = (0, 0);
        frames(&mut v, &mut w, 1);
        assert_eq!(
            v.arrow.unwrap().target,
            a.target,
            "ARROW records a fixed position"
        );
    }

    #[test]
    fn arrowcar_follows_the_car_and_is_not_drawn_while_he_drives_it() {
        // He stands at block (10, 10)'s centre, (672, 672); the car is two
        // blocks east.
        let mut v = vm("189 (12,10,4) FUTURECAR 18 256\n-1\n\
            0 PARKED_ON 189 0 0 0 0\n1 ARROWCAR 189 0 0 0 20\n2 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake {
            block: Some((10, 10)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        assert_eq!(w.paid, vec![20], "ARROWCAR pays p5");
        let a = v.arrow.unwrap();
        assert_eq!(a.follows, Follows::Car(0));
        assert_eq!([a.target[0] >> 16, a.target[1] >> 16], [800, 672]);
        assert_eq!(a.at.unwrap().2, 768, "east");
        // The car moves north of him: the arrow turns to it.
        w.made[0].at = (672 << 16, 400 << 16);
        frames(&mut v, &mut w, 1);
        assert_eq!(v.arrow.unwrap().at.unwrap().2, 0, "north");
        // At its wheel his position is the car's: the original skips it.
        w.driving = Some(7000);
        frames(&mut v, &mut w, 1);
        assert_eq!(v.arrow.unwrap().at, None);
        w.driving = None;
        frames(&mut v, &mut w, 1);
        assert!(v.arrow.unwrap().at.is_some());
    }

    #[test]
    fn a_line_with_a_sixth_number_loads_as_an_unreadable_command_and_stops_there() {
        // London 1961's `7260 MOBILE_BRIEF 0 -1 -1 0 0 1440`.
        let mut v = vm("-1\n0 MOBILE_BRIEF 0 1 1 0 0 1440\n1 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 5);
        assert!(v.briefs.is_empty(), "no brief");
        assert_eq!(on(&v), (0, "MOBILE_BRIEF"), "it stays there");
        assert!(v.log.iter().any(|l| l.contains("sixth number")));
    }

    #[test]
    fn red_arrowcar_is_a_red_arrow_that_follows_the_car_beside_the_plain_one() {
        // London's `RED_ARROWCAR` (gta8_uk.exe, docs/M6B_PROBES.md): the red
        // arrow's slot, so `ARROW_OFF` leaves it and `RED_ARROW_OFF` takes it.
        let mut v = vm(
            "189 (12,10,4) FUTURECAR 18 256\n190 (14,10,4) FUTURECAR 18 256\n-1\n\
            0 PARKED_ON 189 0 0 0 0\n1 PARKED_ON 190 0 0 0 0\n\
            2 RED_ARROWCAR 189 0 0 0 20\n3 ARROWCAR 190 0 0 0 0\n\
            4 SURVIVE 0 0 0 3 0\n5 ARROW_OFF 0 0 0 0 0\n6 SURVIVE 0 0 0 3 0\n\
            7 RED_ARROW_OFF 0 0 0 0 0\n8 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake {
            block: Some((10, 10)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 4);
        assert_eq!(w.paid, vec![20], "it pays p5");
        let red = v.red_arrow.unwrap();
        assert_eq!(red.follows, Follows::Car(0));
        assert_eq!([red.target[0] >> 16, red.target[1] >> 16], [800, 672]);
        assert_eq!(red.at.unwrap().2, 768, "east");
        assert_eq!(v.arrow.unwrap().follows, Follows::Car(1), "both show");
        // It follows the car.
        w.made[0].at = (672 << 16, 400 << 16);
        frames(&mut v, &mut w, 1);
        assert_eq!(v.red_arrow.unwrap().at.unwrap().2, 0, "north");
        // At its wheel it is not drawn.
        w.driving = Some(7000);
        frames(&mut v, &mut w, 1);
        assert_eq!(v.red_arrow.unwrap().at, None);
        w.driving = None;
        let mut n = 0;
        while v.arrow.is_some() && n < 30 {
            frames(&mut v, &mut w, 1);
            n += 1;
        }
        assert!(v.arrow.is_none(), "ARROW_OFF took the plain arrow");
        assert!(v.red_arrow.is_some(), "and left the red one");
        frames(&mut v, &mut w, 8);
        assert!(v.red_arrow.is_none(), "RED_ARROW_OFF took it");
    }

    #[test]
    fn london_drive_by_switches_advance() {
        for (op, enabled) in [("PLAYER_DRIVE_BY", true), ("PLAYER_DRIVE_BY_OFF", false)] {
            let mut v = vm(&format!("-1\n0 {op} 0 0 0 0 0\n1 DONOWT 0 0 0 0 0\n-1\n"));
            v.drive_by = !enabled;
            frames(&mut v, &mut Fake::default(), 2);
            assert_eq!(v.drive_by, enabled);
            assert_eq!(on(&v), (1, "DONOWT"));
        }
    }

    #[test]
    fn red_arrowcar_of_an_unmade_car_changes_nothing_and_moves_on() {
        let mut v = vm("189 (12,10,4) FUTURECAR 18 256\n-1\n\
            0 RED_ARROWCAR 189 0 0 0 20\n1 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert!(v.red_arrow.is_none());
        assert_eq!(w.paid, vec![20]);
        assert_eq!(on(&v), (1, "DONOWT"));
    }

    #[test]
    fn steal_waits_for_him_at_the_wheel_then_pays() {
        let mut v = vm(&format!(
            "{CAR_189}0 PARKED_ON 189 0 0 0 0\n1 STEAL 189 0 -1 0 5000\n2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 50);
        assert_eq!(on(&v), (1, "STEAL"), "with no p4 it waits for good");
        w.driving = Some(1);
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (1, "STEAL"), "some other car");
        w.driving = Some(7000);
        w.health = Some(0);
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (1, "STEAL"));
        assert!(w.paid.is_empty());
        assert_eq!(w.steal_sounds, 0);
        w.health = Some(100);
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (2, "DONOWT"));
        assert_eq!(w.steal_sounds, 1);
        assert_eq!(w.paid, vec![5000]);
    }

    #[test]
    fn steal_with_p4_takes_p3_p4_frames_after_arriving() {
        let mut v = vm(&format!(
            "{CAR_189}0 PARKED_ON 189 0 0 0 0\n1 STEAL 189 0 3 3 5000\n\
             2 DONOWT 0 0 0 0 0\n3 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        // Frame 1 makes the car; STEAL runs on frames 2, 3 and 4.
        frames(&mut v, &mut w, 3);
        assert_eq!(on(&v), (1, "STEAL"));
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (3, "DONOWT"), "p3, unpaid");
        assert!(w.paid.is_empty());
    }

    #[test]
    fn bank_alarm_uses_p4_and_advances_without_pay_even_when_full() {
        let mut v = vm("241 (128,141,3) DUMMY 0 0\n242 (35,61,4) DUMMY 0 0\n-1\n\
             0 BANK_ALARM_ON 242 20 99 241 37\n10 DONOWT 0 0 0 0 0\n\
             20 BANK_ALARM_ON 0 0 99 241 51\n21 BANK_ALARM_ON 0 0 99 242 73\n\
             22 BANK_ALARM_ON 0 0 99 242 73\n23 BANK_ALARM_ON 0 0 99 242 73\n\
             24 BANK_ALARM_ON 0 -1 99 241 37\n99 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (20, "BANK_ALARM_ON"));
        assert_eq!(v.bank_alarms[0], Some([8224, 9056, 192]));
        frames(&mut v, &mut w, 5);
        let first = Some([8224, 9056, 192]);
        let second = Some([2272, 3936, 256]);
        assert_eq!(v.bank_alarms, [first, first, second, second, second]);
        assert_eq!(v.decls[v.decl_index(241)].second, -1);
        assert!(!v.procs[0].in_use);
        assert!(w.paid.is_empty());
    }

    #[test]
    fn nyc_freeze_timed_runs_the_mobile_brief_on_the_next_frame() {
        let mut v = vm(
            "-1\n4100 FREEZE_TIMED 25 0 0 0 0\n4102 MOBILE_BRIEF 0 0 0 0 1097\n\
            4103 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (4102, "MOBILE_BRIEF"));
        assert_eq!(v.freeze_timer, 24);
        frames(&mut v, &mut w, 1);
        assert_eq!(
            v.drain_briefs(),
            [Brief::Box {
                icon: BriefKind::Mobile,
                key: 1097
            }]
        );
        frames(&mut v, &mut w, 22);
        assert_eq!(v.freeze_timer, 1);
        frames(&mut v, &mut w, 2);
        assert_eq!(v.freeze_timer, 0);
    }

    #[test]
    fn freeze_enter_and_unfreeze_enter_tell_the_world_pay_and_take_p2() {
        // [1]'s `3516 FREEZE_ENTER 0 0 0 0 0` and [2]'s
        // `2950 UNFREEZE_ENTER 0 2676 2676 0 0`.
        let mut v = vm("-1\n0 FREEZE_ENTER 0 0 0 0 0\n1 UNFREEZE_ENTER 0 3 3 0 9\n\
             2 DONOWT 0 0 0 0 0\n3 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert_eq!(w.freezes, vec![true, false]);
        assert_eq!(w.paid, vec![9]);
        assert_eq!(on(&v), (3, "DONOWT"));
        assert!(v.log.iter().any(|l| l == "mission: Enter frozen"));
    }

    #[test]
    fn freeze_timed_replaces_the_signed_timer_and_pays_on_the_success_branch() {
        let mut v = vm("-1\n1 FREEZE_TIMED 500 10 99 0 37\n99 DONOWT 0 -1 0 0 0\n\
            10 FREEZE_TIMED 3 11 99 0 13\n11 FREEZE_TIMED 0 12 99 0 7\n\
            12 FREEZE_TIMED -7 -1 99 0 0\n-1\n");
        let mut w = Fake::default();
        for expected in [499, 2, 0, -7, -7] {
            frames(&mut v, &mut w, 1);
            assert_eq!(v.freeze_timer, expected);
        }
        assert_eq!(w.paid, [37, 13, 7]);
    }

    #[test]
    fn bank_alarm_off_uses_the_remembered_slot_and_pays_even_when_silent() {
        let mut v = vm("241 (128,141,3) DUMMY 0 0\n242 (35,61,4) DUMMY 0 0\n\
            243 (128,141,3) DUMMY 0 0\n-1\n0 BANK_ALARM_ON 0 0 0 241 0\n\
            1 BANK_ALARM_ON 0 0 0 242 0\n2 BANK_ALARM_ON 0 0 0 241 0\n\
            3 BANK_ALARM_OFF 243 365 99 242 37\n99 DONOWT 0 0 0 0 0\n\
            365 BANK_ALARM_OFF 241 0 0 0 0\n370 BANK_ALARM_OFF 241 0 99 0 53\n\
            371 BANK_ALARM_ON 0 0 0 242 0\n372 BANK_ALARM_OFF 241 -1 99 0 7\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 4);
        let first = Some([8224, 9056, 192]);
        let second = Some([2272, 3936, 256]);
        assert_eq!(on(&v), (365, "BANK_ALARM_OFF"));
        assert_eq!(v.bank_alarms, [first, second, first, None, None]);
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (370, "BANK_ALARM_OFF"));
        frames(&mut v, &mut w, 1);
        assert_eq!(v.bank_alarms, [first, second, None, None, None]);
        frames(&mut v, &mut w, 1);
        assert_eq!(v.bank_alarms[2], second);
        frames(&mut v, &mut w, 1);
        assert_eq!(v.bank_alarms, [first, second, None, None, None]);
        assert!(!v.procs[0].in_use);
        assert_eq!(w.paid, [37, 53, 7]);
    }

    #[test]
    fn arrowped_placement_after_the_ped_boards_matches_the_dos_capture() {
        let mut v = vm(
            "252 (6800,7790,256) FUTUREPED 0 512\n-1\n0 ARROWPED 252 0 -1 0 0\n1 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake {
            at: Some((6816, 7840)),
            depth: Some(78),
            ped: Some([6800 << 16, 7790 << 16, 254 << 16]),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 1);
        // In the probe CHANGE_PED_TYPE 2 sent him to a car. At state 7
        // his slot still held this position, just beyond the view rectangle.
        w.ped = Some([6818 << 16, 7641 << 16, 254 << 16]);
        frames(&mut v, &mut w, 20);
        let (x, y, _) = v.arrow.unwrap().at.unwrap();
        assert_eq!((x, y), (446_713_878, 510_460_006));
    }

    #[test]
    fn arrowped_reads_the_raw_slot_and_only_minus_one_preserves_the_marker() {
        for (kind, nums, expected) in [
            ("FUTUREPED", "-1 0", Follows::Point),
            ("FUTUREPED", "0 512", Follows::Ped(0)),
            ("FUTUREPED", "99 0", Follows::Ped(99)),
            ("DUMMY", "0 12", Follows::Ped(12)),
            ("FUTURECAR", "18 256", Follows::Ped(18)),
        ] {
            let mut v = vm(&format!(
                "250 (6900,7800,256) TARGET 0 0\n252 (6800,7790,256) {kind} {nums}\n-1\n\
                 0 ARROW 250 0 -1 0 0\n10 ARROWPED 252 20 99 0 37\n\
                 99 DONOWT 0 0 0 0 0\n20 DONOWT 0 0 0 0 0\n-1\n"
            ));
            let mut w = Fake::default();
            frames(&mut v, &mut w, 2);
            assert_eq!(v.arrow.unwrap().follows, expected);
            assert_eq!(on(&v), (20, "DONOWT"));
            assert_eq!(w.paid, [37]);
        }
    }

    #[test]
    fn arrowcar_without_a_bound_car_preserves_the_marker_and_advances() {
        for kind in ["FUTURECAR", "DUMMY", "TARGET", "HELLS"] {
            let mut v = vm(&format!(
                "10 (12,10,4) FUTURECAR 18 0\n11 (20,10,4) {kind} 0 0\n-1\n\
                 0 PARKED_ON 10 0 0 0 0\n1 ARROW 10 0 0 0 0\n2 ARROWCAR 11 4 0 0 20\n\
                 3 END 0 0 0 0 0\n4 DONOWT 0 0 0 0 0\n-1\n"
            ));
            let mut w = Fake::default();
            frames(&mut v, &mut w, 2);
            let before = v.arrow.unwrap();
            frames(&mut v, &mut w, 1);
            assert_eq!(on(&v), (4, "DONOWT"));
            assert_eq!(w.paid, [20]);
            assert_eq!(v.arrow.unwrap().follows, Follows::Point);
            assert_eq!(v.arrow.unwrap().target, before.target);
        }
    }

    #[test]
    fn steal_times_out_on_an_unbound_target_while_driving_another_car() {
        for kind in ["FUTURECAR", "HELLS", "DUMMY", "TARGET"] {
            let mut v = vm(&format!(
                "189 (12,10,4) FUTURECAR 18 0\n293 (106,119,4) {kind} 0 0\n-1\n\
                 0 PARKED_ON 189 0 0 0 0\n1 STEAL 293 2 3 2 5000\n\
                 2 END 0 0 0 0 0\n3 DONOWT 0 0 0 0 0\n-1\n"
            ));
            let mut w = Fake {
                driving: Some(7000),
                ..Fake::default()
            };
            frames(&mut v, &mut w, 2);
            assert_eq!(on(&v), (1, "STEAL"));
            frames(&mut v, &mut w, 1);
            assert_eq!(on(&v), (3, "DONOWT"), "{kind}");
            assert!(w.paid.is_empty());
            assert_eq!(w.steal_sounds, 0);
        }
    }

    /// NYC's player: `294 PLAYER`, beside car 293.
    const PLAYER_294: &str = "294 1 (105,119,4) PLAYER 293 256\n";

    #[test]
    fn get_car_info_captures_the_starting_car_then_the_last_occupied_car() {
        let mut v = vm("1 1 (6,9,4) PARKED 31 0\n2 1 (7,9,4) PARKED 22 0\n\
            209 1 (6,9,4) PLAYER 2 0\n14050 (0,0,0) DUMMY 0 0\n\
            14040 (8352,8224,256) FUTUREPED 0 0\n-1\n\
            0 GET_CAR_INFO 209 1 90 14050 10\n1 PED_ON 14040 0 90 147 0\n\
            24081 GET_CAR_INFO 209 0 90 14050 20\n24082 PED_BACK 14050 0 90 14040 0\n\
            24083 GET_CAR_INFO 14040 90 24084 14050 80\n\
            24084 RESET 0 -1 0 0 0\n90 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake {
            spawns_peds: true,
            ..Fake::default()
        };
        v.place_parked(&mut w);
        frames(&mut v, &mut w, 1);
        assert_eq!(v.bound_car(v.decl_index(14050)), Some(1));
        // Board a taxi from traffic and leave it before the next capture.
        let taxi = w.car_on(22, [8, 9, 4], 0).unwrap();
        w.driving = Some(taxi);
        frames(&mut v, &mut w, 1);
        w.driving = None;
        frames(&mut v, &mut w, 1);
        assert_eq!(v.cars, [7000, 7001, taxi]);
        // [203] uses the captured car even if the player changes vehicles.
        w.driving = Some(7000);
        frames(&mut v, &mut w, 1);
        assert_eq!(v.boarding.get(&14040), Some(&(14050, taxi)));
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (24084, "RESET"), "pedestrian still on foot");
        assert_eq!(v.bound_car(v.decl_index(14050)), Some(2));
        assert_eq!(w.paid, [10, 20]);
        frames(&mut v, &mut w, 1);
        assert_eq!(v.bound_car(v.decl_index(14050)), None);
        assert!(w.parked.is_empty());
    }

    #[test]
    fn expl_last_blows_up_his_starting_car_then_the_car_he_is_in_or_last_left() {
        // London's `733 EXPL_LAST 0 0 0 0 0`. In the base game it blew up the
        // PLAYER's starting car before he had boarded any, the car he sat
        // in, and the car he had just got out of (docs/M6B_PROBES.md).
        let mut v = vm("1 1 (6,9,4) PARKED 31 0\n2 1 (7,9,4) PARKED 22 0\n\
            209 1 (6,9,4) PLAYER 2 0\n-1\n\
            0 EXPL_LAST 0 0 0 0 10\n1 EXPL_LAST 0 0 0 0 0\n\
            2 EXPL_LAST 0 -1 0 0 0\n3 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        v.place_parked(&mut w);
        frames(&mut v, &mut w, 1);
        assert_eq!(w.exploded, [7001], "his starting car, not the first one");
        assert_eq!(w.paid, [10]);
        let taxi = w.car_on(22, [8, 9, 4], 0).unwrap();
        w.driving = Some(taxi);
        frames(&mut v, &mut w, 1);
        assert_eq!(w.exploded, [7001, taxi], "the car he sits in");
        w.driving = None;
        frames(&mut v, &mut w, 1);
        assert_eq!(w.exploded, [7001, taxi, taxi], "the car he got out of");
        assert!(v.procs.iter().all(|p| !p.in_use), "p2 of -1 ends it");
    }

    #[test]
    fn expl_last_with_no_car_of_his_changes_nothing_pays_and_takes_p2() {
        let mut v = vm("-1\n0 EXPL_LAST 0 2 0 0 5\n1 DONOWT 0 0 0 0 0\n2 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert!(w.exploded.is_empty());
        assert_eq!(w.paid, [5]);
        assert_eq!(on(&v), (2, "DONOWT"));
    }

    #[test]
    fn get_car_info_requires_both_labels_and_reuses_existing_car_handles() {
        let mut v = vm("2 1 (6,9,4) PLAYER 1 0\n20 (0,0,0) FUTURECAR 0 0\n-1\n\
            0 GET_CAR_INFO 2 1 9 20 3\n1 GET_CAR_INFO 2 2 9 20 4\n\
            2 GET_CAR_INFO 999 9 3 20 8\n3 GET_CAR_INFO 2 9 4 999 16\n\
            4 DONOWT 0 0 0 0 0\n9 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake {
            driving: Some(72),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 4);
        assert_eq!(on(&v), (4, "DONOWT"));
        assert_eq!(v.cars, [72]);
        assert_eq!(v.bound_car(1), Some(0));
        assert_eq!(w.paid, [3, 4]);
    }

    #[test]
    fn is_ped_in_car_asks_after_his_ped_and_its_cars_model() {
        let script = format!(
            "{PLAYER_294}-1\n0 IS_PED_IN_CAR 294 0 3 -1 10\n1 IS_PED_IN_CAR 294 0 3 18 10\n\
             2 DONOWT 0 0 0 0 0\n3 DONOWT 0 0 0 0 0\n-1\n"
        );
        let mut v = vm(&script);
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (3, "DONOWT"), "on foot: p3");
        let mut v = vm(&script);
        w.in_car = Some(18);
        frames(&mut v, &mut w, 2);
        assert_eq!(on(&v), (2, "DONOWT"), "any car, then model 18");
        assert_eq!(w.paid, vec![10, 10]);
        let mut v = vm(&script);
        w.in_car = Some(5);
        frames(&mut v, &mut w, 2);
        assert_eq!(on(&v), (3, "DONOWT"), "not model 18: p3");
    }

    #[test]
    fn is_ped_in_car_takes_failure_for_an_unbound_target() {
        for kind in ["FUTUREPED", "DUMMY"] {
            let mut v = vm(&format!(
                "{PLAYER_294}252 1 (8224,9056,256) {kind} 0 512\n-1\n\
                 341 IS_PED_IN_CAR 252 342 340 -1 10\n\
                 342 DONOWT 0 0 0 0 0\n340 DONOWT 0 0 0 0 0\n-1\n"
            ));
            let mut w = Fake {
                in_car: Some(18),
                ..Fake::default()
            };
            frames(&mut v, &mut w, 1);
            assert_eq!(on(&v), (340, "DONOWT"), "{kind}");
            assert!(w.paid.is_empty());
        }
    }

    #[test]
    fn check_car_asks_whether_he_is_in_the_car() {
        let script = format!(
            "{CAR_189}0 PARKED_ON 189 0 0 0 0\n1 CHECK_CAR 189 0 3 -1 7\n\
             2 DONOWT 0 0 0 0 0\n3 DONOWT 0 0 0 0 0\n-1\n"
        );
        let mut v = vm(&script);
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert_eq!(on(&v), (3, "DONOWT"), "not in it: p3");
        let mut v = vm(&script);
        w.made.clear();
        w.driving = Some(7000);
        frames(&mut v, &mut w, 2);
        assert_eq!(on(&v), (2, "DONOWT"));
        assert_eq!(w.paid, vec![7]);
    }

    #[test]
    fn check_car_reads_the_named_parked_car_and_its_current_paint() {
        let mut v = vm(
            "293 1 (106,119,4) PARKED 31 256\n294 (107,119,4) PARKED 31 0\n\
            -1\n0 CHECK_CAR 293 2 1 3 7\n1 CHECK_CAR 293 2 1 3 7\n\
            2 CHECK_CAR 293 3 2 0 9\n3 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake::default();
        v.place_parked(&mut w);
        v.place_parked(&mut w);
        assert_eq!(v.cars, vec![7000, 7001]);
        assert_eq!(
            (w.made[0].block, w.made[0].model, w.made[0].turn),
            ([106, 119, 4], 31, 256)
        );
        w.driving = Some(7001);
        w.colour = Some(2);
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (1, "CHECK_CAR"));
        w.driving = Some(7000);
        w.colour = Some(1);
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (1, "CHECK_CAR"));
        assert!(w.paid.is_empty());
        w.colour = Some(2);
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (2, "CHECK_CAR"));
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (2, "CHECK_CAR"));
        assert_eq!(w.paid, vec![7]);
        w.colour = None;
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (3, "DONOWT"));
        assert_eq!(w.paid, vec![7, 9]);
    }

    #[test]
    fn check_car_takes_failure_when_the_target_has_no_car() {
        for kind in ["FUTURECAR", "HELLS", "PARKED"] {
            let mut v = vm(&format!(
                "189 (10,10,4) {kind} 0 0\n-1\n\
                0 CHECK_CAR 189 1 2 -1 7\n1 DONOWT 0 0 0 0 0\n2 DONOWT 0 0 0 0 0\n-1\n"
            ));
            let mut w = Fake {
                no_room: true,
                ..Fake::default()
            };
            v.place_parked(&mut w);
            frames(&mut v, &mut w, 1);
            assert_eq!(on(&v), (2, "DONOWT"), "{kind}");
            assert!(w.paid.is_empty());
        }
    }

    #[test]
    fn dead_arrested_polls_until_death_or_arrest_without_paying() {
        for arrested in [false, true] {
            let mut v = vm(&format!(
                "{PLAYER_294}-1\n6840 DEAD_ARRESTED 294 0 6840 -1 40\n6841 DONOWT 0 0 0 0 0\n-1\n"
            ));
            let mut w = Fake::default();
            frames(&mut v, &mut w, 3);
            assert_eq!(on(&v), (6840, "DEAD_ARRESTED"));
            if arrested {
                w.arrested = true;
            } else {
                w.health = Some(0);
            }
            frames(&mut v, &mut w, 1);
            assert_eq!(on(&v), (6841, "DONOWT"));
            assert!(w.paid.is_empty());
        }
    }

    #[test]
    fn dead_arrested_requires_a_player_target() {
        let mut v = vm(&format!(
            "{CAR_189}0 DEAD_ARRESTED 189 1 2 0 40\n1 DONOWT 0 0 0 0 0\n2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake {
            health: Some(0),
            arrested: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (2, "DONOWT"));
        assert!(w.paid.is_empty());
    }

    #[test]
    fn is_ped_arrested_polls_until_arrest_without_paying() {
        // Section [1]'s side process 235, with p5 made 40 to catch a payment.
        let mut v = vm(&format!(
            "{PLAYER_294}-1\n235 IS_PED_ARRESTED 294 0 235 -1 40\n236 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        assert_eq!(on(&v), (235, "IS_PED_ARRESTED"));
        // Dying is DEAD_ARRESTED's business, not this command's.
        w.health = Some(0);
        frames(&mut v, &mut w, 3);
        assert_eq!(on(&v), (235, "IS_PED_ARRESTED"));
        w.arrested = true;
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (236, "DONOWT"));
        assert!(w.paid.is_empty());
    }

    #[test]
    fn is_ped_arrested_requires_a_player_target() {
        let mut v = vm(&format!(
            "{CAR_189}0 IS_PED_ARRESTED 189 1 2 0 40\n1 DONOWT 0 0 0 0 0\n2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake {
            arrested: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (2, "DONOWT"));
        assert!(w.paid.is_empty());
    }

    #[test]
    fn is_goal_dead_waits_for_the_car_or_him_to_go() {
        // A FUTURECAR not yet made has the default health, 100: p3.
        let mut v = vm(&format!(
            "{CAR_189}0 IS_GOAL_DEAD 189 0 0 0 0\n1 PARKED_ON 189 0 0 0 0\n\
             2 IS_GOAL_DEAD 189 0 2 0 40\n3 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 5);
        assert_eq!(on(&v), (2, "IS_GOAL_DEAD"), "the car is whole");
        w.made[0].health = 0;
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (3, "DONOWT"), "written off");
        assert_eq!(w.paid, vec![40]);
        let mut v = vm(&format!(
            "{PLAYER_294}-1\n0 IS_GOAL_DEAD 294 0 0 0 0\n1 DONOWT 0 0 0 0 0\n-1\n"
        ));
        w.health = Some(0);
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (1, "DONOWT"), "he is dead");
    }

    #[test]
    fn is_goal_dead_distinguishes_unspawned_targets_from_removed_cars() {
        for kind in ["MODEL", "PED", "HELLS", "PARKED"] {
            let mut v = vm(&format!(
                "293 (106,119,4) {kind} 31 0\n-1\n\
                 150 IS_GOAL_DEAD 293 151 152 0 40\n\
                 151 DONOWT 0 0 0 0 0\n152 DONOWT 0 0 0 0 0\n-1\n"
            ));
            let mut w = Fake::default();
            v.place_parked(&mut w);
            // The parked car had a fleet serial before it disappeared.
            w.made.clear();
            frames(&mut v, &mut w, 1);
            if kind == "PARKED" || kind == "HELLS" {
                assert_eq!(on(&v), (151, "DONOWT"));
                assert_eq!(w.paid, vec![40]);
            } else {
                assert_eq!(on(&v), (152, "DONOWT"), "{kind}");
                assert!(w.paid.is_empty());
            }
        }
    }

    #[test]
    fn change_ped_type_sends_the_made_ped_after_his_goal_and_takes_p2_unpaid() {
        // [102]'s shape: `CHANGE_PED_TYPE <ped> 0 -1 22 <PLAYER>`. 2 is the
        // PLAYER, 267 the ped PED_ON makes (serial 9001), 268 one never
        // made, 20 a car (serial 7000), followed where it goes.
        let decls = "2 1 (6,9,1) PLAYER 84 256\n\
             20 1 (7,9,4) PARKED 31 0\n\
             267 1 (2915,2395,256) FUTUREPED 0 0\n\
             268 1 (3000,2400,256) FUTUREPED 0 0\n-1\n\
             0 PED_ON 267 0 0 146 0\n";
        let cases = [
            ("267 0 -1 22 2", PedGoal::Player),
            ("267 0 -1 4 0", PedGoal::None),
            ("267 0 -1 42 268", PedGoal::Point([3000, 2400, 256])),
            (
                "267 0 -1 5 267",
                PedGoal::Ped {
                    slot: 0,
                    at: [6800, 7790, 254],
                },
            ),
            (
                "267 0 -1 2 20",
                PedGoal::Car {
                    car: 7000,
                    at: [7 * 64 + 32, 9 * 64 + 32, 256],
                },
            ),
        ];
        for (args, goal) in cases {
            let mut v = vm(&format!(
                "{decls}1 CHANGE_PED_TYPE {args}\n2 DONOWT 0 0 0 0 0\n-1\n"
            ));
            let mut w = Fake {
                spawns_peds: true,
                ped: Some([6800 << 16, 7790 << 16, 254 << 16]),
                ..Fake::default()
            };
            v.place_parked(&mut w);
            frames(&mut v, &mut w, 4);
            assert_eq!(on(&v), (2, "DONOWT"), "{args}");
            let ty = args.split(' ').nth(3).unwrap().parse().unwrap();
            // PED_ON gives him the FUTUREPED's type 0 first.
            assert_eq!(
                w.ped_types,
                vec![(9001, 0, PedGoal::None), (9001, ty, goal)],
                "{args}"
            );
            assert!(w.paid.is_empty(), "{args}");
            assert!(
                v.drain_log()
                    .iter()
                    .any(|l| l.contains("pedestrian 267 becomes type"))
            );
        }
        // A car that was never made gives a type 2 nothing to board.
        let mut v = vm(&format!(
            "{decls}1 CHANGE_PED_TYPE 267 0 -1 2 20\n2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake {
            spawns_peds: true,
            no_room: true,
            ..Fake::default()
        };
        v.place_parked(&mut w);
        frames(&mut v, &mut w, 4);
        assert_eq!(
            w.ped_types,
            vec![(9001, 0, PedGoal::None), (9001, 2, PedGoal::None)]
        );
        // A ped never made is left alone, and the process still goes on.
        let mut v = vm(&format!(
            "{decls}1 CHANGE_PED_TYPE 268 0 -1 22 2\n2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake {
            spawns_peds: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 4);
        assert_eq!(on(&v), (2, "DONOWT"));
        // Only PED_ON's 267 takes a type.
        assert_eq!(w.ped_types, vec![(9001, 0, PedGoal::None)]);
    }

    #[test]
    fn ped_back_walks_him_to_the_taxi_and_seats_him_for_good() {
        // [1]'s shape: `333 PED_BACK 253 0 400 252`, then the poll. 20 is a
        // taxi (it has a back door), 21 a Bulldog, 22 a car never made,
        // 267 the man PED_ON makes (serial 9001), 268 one never made.
        let decls = "2 1 (6,9,1) PLAYER 84 256\n\
             20 1 (7,9,4) PARKED 22 0\n\
             21 1 (9,9,4) PARKED 31 0\n\
             22 (8,9,4) FUTURECAR 22 0\n\
             267 1 (2915,2395,256) FUTUREPED 0 0\n\
             268 1 (3000,2400,256) FUTUREPED 0 0\n-1\n\
             0 PED_ON 267 0 0 146 0\n";
        let script = |args: &str| {
            vm(&format!(
                "{decls}1 PED_BACK {args} 0\n2 IS_PED_IN_CAR 267 3 2 22 0\n\
                 3 DONOWT 0 0 0 0 0\n9 DONOWT 0 0 0 0 0\n-1\n"
            ))
        };
        let taxi = [7 * 64 + 32, 9 * 64 + 32];
        let mut v = script("20 0 9 267");
        let mut w = Fake {
            spawns_peds: true,
            ped: Some([(taxi[0] + 100) << 16, taxi[1] << 16, 254 << 16]),
            ..Fake::default()
        };
        v.place_parked(&mut w);
        frames(&mut v, &mut w, 4);
        // An order, not a wait: the poll waits for him.
        assert_eq!(on(&v), (2, "IS_PED_IN_CAR"));
        assert!(w.sent.contains(&(9001, [taxi[0], taxi[1], 254])));
        assert!(w.removed.is_empty());
        assert!(
            v.drain_log()
                .iter()
                .any(|l| l == "mission: pedestrian 267 goes to car 20")
        );
        // 22 pixels off, at the back door, he is in.
        w.ped = Some([(taxi[0] + 22) << 16, taxi[1] << 16, 254 << 16]);
        frames(&mut v, &mut w, 2);
        assert_eq!(w.removed, vec![9001]);
        assert_eq!(on(&v), (3, "DONOWT"));
        assert_eq!(v.passengers, BTreeMap::from([(267, 7000)]));
        assert!(v.ped_serials.is_empty() && v.boarding.is_empty());
        assert!(
            v.drain_log()
                .iter()
                .any(|l| l == "mission: pedestrian 267 gets into car 20")
        );
        // Where he is is where the taxi is, and he dies with it.
        w.made[0].at = (1000 << 16, 2000 << 16);
        assert_eq!(v.target_pixels(267, &w), Some([1000, 2000, 256]));
        assert!(!v.destroyed(267, &w));
        w.made[0].health = 0;
        assert!(v.destroyed(267, &w));

        // Nobody to send, or no car to send him to: p3.
        for args in ["20 0 9 268", "22 0 9 267"] {
            let mut v = script(args);
            let mut w = Fake {
                spawns_peds: true,
                ..Fake::default()
            };
            v.place_parked(&mut w);
            frames(&mut v, &mut w, 4);
            assert_eq!(on(&v), (9, "DONOWT"), "{args}");
            assert!(w.sent.is_empty(), "{args}");
        }
        // A car with no back door is the original's fatal error.
        let mut v = script("21 0 9 267");
        let mut w = Fake {
            spawns_peds: true,
            ..Fake::default()
        };
        v.place_parked(&mut w);
        frames(&mut v, &mut w, 4);
        assert_eq!(on(&v), (1, "PED_BACK"));
        assert!(v.boarding.is_empty());
    }

    #[test]
    fn ped_back_lets_him_stop_when_the_taxi_is_written_off() {
        let mut v = vm("20 1 (7,9,4) PARKED 22 0\n\
             267 1 (2915,2395,256) FUTUREPED 0 0\n-1\n\
             0 PED_ON 267 0 0 146 0\n1 PED_BACK 20 0 0 267 0\n2 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake {
            spawns_peds: true,
            ped: Some([600 << 16, 608 << 16, 254 << 16]),
            ..Fake::default()
        };
        v.place_parked(&mut w);
        frames(&mut v, &mut w, 3);
        assert_eq!(v.boarding.len(), 1);
        w.made[0].health = 0;
        w.sent.clear();
        frames(&mut v, &mut w, 1);
        assert!(v.boarding.is_empty() && v.passengers.is_empty());
        // Sent to where he stands: he stops there.
        assert_eq!(w.sent, vec![(9001, [600, 608, 254])]);
        assert!(w.removed.is_empty());
    }

    #[test]
    fn bank_robbery_pays_and_takes_p2() {
        let mut v = vm(
            "-1\n0 BANK_ROBBERY -1 0 0 0 7\n1 BANK_ROBBERY 253 -1 -1 241 0\n\
             2 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake::default();
        frames(&mut v, &mut w, 4);
        assert_eq!(w.robberies, 2);
        assert_eq!(w.paid, vec![7]);
        // [202]'s `2479 BANK_ROBBERY 279 -1 -1`: p2 of -1 ends the process.
        assert!(jobs(&v).is_empty());
    }

    #[test]
    fn ped_declarations_are_made_at_the_start_and_take_their_types() {
        // [203]'s line: a leader (type 4) and a follower (type 5) after
        // him, and one standing without the `1`.
        let script = "470 1 (11000,6000,256) PED 4 768 145\n\
             480 1 (11000,6030,256) PED 5 768 146 470\n\
             490 (11100,6000,256) PED 0 0 147\n-1\n\
             0 DONOWT 0 0 0 0 0\n-1\n";
        let mut v = vm(script);
        let mut w = Fake {
            spawns_peds: true,
            ped: Some([11000 << 16, 6000 << 16, 254 << 16]),
            ..Fake::default()
        };
        v.place_peds(&mut w);
        assert_eq!(w.peds_made, 3);
        assert_eq!(
            v.ped_serials
                .iter()
                .map(|(&l, &s)| (l, s))
                .collect::<Vec<_>>(),
            vec![(470, 9001), (480, 9002), (490, 9003)]
        );
        assert_eq!(
            w.ped_types,
            vec![
                (9001, 4, PedGoal::None),
                (
                    9002,
                    5,
                    PedGoal::Ped {
                        slot: 0,
                        at: [11000, 6000, 254]
                    }
                ),
                (9003, 0, PedGoal::None),
            ]
        );
        // Only the one without the `1` goes at the mission's cleanup.
        assert_eq!(v.temporary_peds, vec![9003]);
        // Made once: a second call (a checkpoint's) makes nobody.
        v.place_peds(&mut w);
        assert_eq!(w.peds_made, 3);
    }

    #[test]
    fn is_ped_stunned_waits_until_the_made_ped_is_down() {
        // MIAMI's [102] 17722, after PED_ON; p5 made 40 to catch a
        // payment.
        let script = "3750 1 (11136,12640,256) FUTUREPED 0 0\n-1\n\
             0 PED_ON 3750 0 0 146 0\n17722 IS_PED_STUNNED 3750 0 17722 0 40\n\
             17723 DONOWT 0 0 0 0 0\n-1\n";
        // Not made yet: nobody to be down.
        let mut v = vm(script);
        let mut w = Fake {
            stunned: vec![9001],
            ..Fake::default()
        };
        frames(&mut v, &mut w, 4);
        assert_eq!(on(&v), (17722, "IS_PED_STUNNED"));
        let mut v = vm(script);
        let mut w = Fake {
            spawns_peds: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 4);
        assert_eq!(on(&v), (17722, "IS_PED_STUNNED"), "he stands");
        assert!(w.paid.is_empty());
        w.stunned.push(9001);
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (17723, "DONOWT"));
        assert_eq!(w.paid, vec![40]);
    }

    #[test]
    fn is_ped_stunned_takes_p3_for_the_dead_and_the_player() {
        let made = "3750 1 (11136,12640,256) FUTUREPED 0 0\n-1\n\
             0 PED_ON 3750 0 0 146 0\n1 IS_PED_STUNNED 3750 2 3 0 40\n\
             2 DONOWT 0 0 0 0 0\n3 DONOWT 0 0 0 0 0\n-1\n";
        let mut v = vm(made);
        let mut w = Fake {
            spawns_peds: true,
            dead_peds: vec![9001],
            stunned: vec![9001],
            ..Fake::default()
        };
        frames(&mut v, &mut w, 4);
        assert_eq!(on(&v), (3, "DONOWT"), "a body is not stunned");
        let mut v = vm(&format!(
            "{PLAYER_294}-1\n1 IS_PED_STUNNED 294 2 3 0 40\n\
             2 DONOWT 0 0 0 0 0\n3 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert_eq!(on(&v), (3, "DONOWT"));
        assert!(w.paid.is_empty());
    }

    #[test]
    fn is_goal_dead_takes_p2_once_a_spawned_ped_dies() {
        // NYC's `1720 IS_GOAL_DEAD 267 0 1720 0 0`, after PED_ON.
        let script = "267 1 (2915,2395,256) FUTUREPED 0 0\n-1\n\
             0 PED_ON 267 0 0 146 0\n1720 IS_GOAL_DEAD 267 0 1720 0 40\n\
             2 DONOWT 0 0 0 0 0\n-1\n";
        // PED_ON made nothing: an unspawned FUTUREPED is alive.
        let mut v = vm(script);
        let mut w = Fake {
            dead_peds: vec![9001],
            ..Fake::default()
        };
        frames(&mut v, &mut w, 4);
        assert_eq!(on(&v), (1720, "IS_GOAL_DEAD"));
        let mut v = vm(script);
        let mut w = Fake {
            spawns_peds: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 4);
        assert_eq!(on(&v), (1720, "IS_GOAL_DEAD"), "he lives");
        assert!(w.paid.is_empty());
        w.dead_peds.push(9001);
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (2, "DONOWT"));
        assert_eq!(w.paid, vec![40]);
    }

    #[test]
    fn is_goal_dead_with_p4_asks_who_killed_the_made_ped() {
        // MIAMI's [102] 23560, 23620 and 23672: 85 is the PLAYER,
        // 11800 and 11810 made peds (serials 9001 and 9002).
        let decls = "85 1 (6,9,1) PLAYER 84 256\n\
             11800 1 (11456,10560,256) FUTUREPED 0 512\n\
             11810 1 (11456,10600,256) FUTUREPED 0 0\n\
             11820 1 (11456,10640,256) FUTUREPED 0 0\n-1\n\
             0 PED_ON 11800 0 0 0 0\n1 PED_ON 11810 0 0 0 0\n";
        let cases = [
            ("85", Killer::Ped(9001), Killer::Player),
            ("11800", Killer::Player, Killer::Ped(9001)),
        ];
        for (killer, wrong, right) in cases {
            let mut v = vm(&format!(
                "{decls}23560 IS_GOAL_DEAD 11810 0 23560 {killer} 50\n3 DONOWT 0 0 0 0 0\n-1\n"
            ));
            let mut w = Fake {
                spawns_peds: true,
                dead_peds: vec![9002],
                ..Fake::default()
            };
            frames(&mut v, &mut w, 4);
            assert_eq!(on(&v), (23560, "IS_GOAL_DEAD"), "dead by nobody's doing");
            w.killers.push((9002, wrong));
            frames(&mut v, &mut w, 2);
            assert_eq!(on(&v), (23560, "IS_GOAL_DEAD"), "{killer}: {wrong:?}");
            assert!(w.paid.is_empty());
            w.killers[0].1 = right;
            frames(&mut v, &mut w, 1);
            assert_eq!(on(&v), (3, "DONOWT"), "{killer}: {right:?}");
            assert_eq!(w.paid, vec![50]);
        }
        // A killer nothing has made never matches; p4 of -1 asks nobody.
        for (killer, takes) in [("11820", 23560), ("-1", 3)] {
            let mut v = vm(&format!(
                "{decls}23560 IS_GOAL_DEAD 11810 0 23560 {killer} 0\n3 DONOWT 0 0 0 0 0\n-1\n"
            ));
            let mut w = Fake {
                spawns_peds: true,
                dead_peds: vec![9002],
                killers: vec![(9002, Killer::Player)],
                ..Fake::default()
            };
            frames(&mut v, &mut w, 4);
            assert_eq!(on(&v).0, takes, "{killer}");
        }
    }

    #[test]
    fn destroy_waits_for_the_car_to_be_written_off_or_gone_then_pays() {
        // Unspawned, the FUTURECAR still stands: no timeout, so the stock
        // scripts' p3 of -1 is never taken and the process lives on.
        let mut v = vm(&format!(
            "{CAR_189}0 DESTROY 189 0 -1 0 10000\n1 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 5);
        assert_eq!(on(&v), (0, "DESTROY"));
        assert!(w.paid.is_empty());
        for gone in [false, true] {
            let mut v = vm(&format!(
                "{CAR_189}0 PARKED_ON 189 0 0 0 0\n1 DESTROY 189 0 -1 0 10000\n\
                 2 DONOWT 0 0 0 0 0\n-1\n"
            ));
            let mut w = Fake::default();
            frames(&mut v, &mut w, 5);
            assert_eq!(on(&v), (1, "DESTROY"), "the car is whole");
            if gone {
                w.made.clear();
            } else {
                w.made[0].health = 0;
            }
            frames(&mut v, &mut w, 1);
            assert_eq!(on(&v), (2, "DONOWT"), "gone: {gone}");
            assert_eq!(w.paid, vec![10000]);
        }
    }

    #[test]
    fn destroy_waits_for_a_spawned_ped_to_die() {
        let script = "252 (8224,9056,256) FUTUREPED 0 512\n-1\n\
             0 PED_ON 252 0 0 140 0\n1 DESTROY 252 0 0 0 2500\n2 DONOWT 0 0 0 0 0\n-1\n";
        // PED_ON made nothing: the FUTUREPED is unbound and still stands.
        let mut v = vm(script);
        let mut w = Fake {
            dead_peds: vec![9001],
            ..Fake::default()
        };
        frames(&mut v, &mut w, 4);
        assert_eq!(on(&v), (1, "DESTROY"));
        assert!(w.paid.is_empty());
        let mut v = vm(script);
        let mut w = Fake {
            spawns_peds: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 4);
        assert_eq!(on(&v), (1, "DESTROY"), "he lives");
        assert!(w.paid.is_empty());
        w.dead_peds.push(9001);
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (2, "DONOWT"));
        assert_eq!(w.paid, vec![2500]);
    }

    #[test]
    fn destroy_takes_p3_p4_frames_after_arriving_unless_the_kill_lands_first() {
        let script = format!(
            "{CAR_189}0 PARKED_ON 189 0 0 0 0\n1 DESTROY 189 2 3 3 700\n\
             2 DONOWT 0 0 0 0 0\n3 DONOWT 0 0 0 0 0\n-1\n"
        );
        // Frame 1 makes the car; DESTROY runs on frames 2, 3 and 4.
        let mut v = vm(&script);
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        assert_eq!(on(&v), (1, "DESTROY"));
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (3, "DONOWT"), "p3, unpaid");
        assert!(w.paid.is_empty());
        // Written off on the expiry frame: the kill is checked first.
        let mut v = vm(&script);
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        w.made[0].health = 0;
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (2, "DONOWT"));
        assert_eq!(w.paid, vec![700]);
        // The stock `2200 DESTROY 741 0 2200 750 0`: p3 is its own label,
        // so each expiry arms the wait afresh.
        let mut v = vm(&format!(
            "{CAR_189}0 PARKED_ON 189 0 0 0 0\n1 DESTROY 189 0 1 3 700\n\
             2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 4);
        assert_eq!(on(&v), (1, "DESTROY"));
        assert_eq!(v.procs[0].state, 1, "expired and re-armed");
        frames(&mut v, &mut w, 1);
        assert_eq!(v.procs[0].state, 7, "p4 + 5, less this frame");
        w.made[0].health = 0;
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (2, "DONOWT"));
        assert_eq!(w.paid, vec![700]);
    }

    #[test]
    fn destroy_of_the_player_pays_once_he_has_no_health() {
        let mut v = vm(&format!(
            "{PLAYER_294}-1\n0 DESTROY 294 0 -1 0 40\n1 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        assert_eq!(on(&v), (0, "DESTROY"));
        w.health = Some(0);
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (1, "DONOWT"));
        assert_eq!(w.paid, vec![40]);
    }

    /// NYC's first garage: door 191, on the east edge of
    /// (114,104) at the original's height 3.
    const DOOR_191: &str = "191 (114,104,3) DOOR 1 11 7\n-1\n";

    #[test]
    fn a_door_is_made_in_the_map_shut_and_off() {
        let mut v = vm(&format!("{DOOR_191}0 DONOWT 0 0 0 0 0\n-1\n"));
        let mut w = Fake::default();
        v.place_doors(&mut w);
        assert_eq!(w.doors, vec!["build [114, 104, 2] 1 7"]);
        let d = &v.doors[0];
        assert_eq!(
            (d.state, d.on, d.first, d.frame),
            (DoorState::Shut, false, 11, 0)
        );
        assert_eq!(
            d.place.face(),
            (115, 104, 2, false),
            "the next block's west edge"
        );
    }

    #[test]
    fn garage_camera_selects_nearby_enabled_doors_on_the_same_layer() {
        let mut v = vm(&format!("{DOOR_191}0 DONOWT 0 0 0 0 0\n-1\n"));
        let pos = ((116_i64 * 32) << 16, (104_i64 * 32) << 16);
        assert_eq!(v.garage_camera_target(pos.0, pos.1, 2), None);
        v.doors[0].on = true;
        for (facing, target) in [
            (0, (114 * 32 - 5, 104 * 32 + 16)),
            (1, (114 * 32 + 37, 104 * 32 + 16)),
            (2, (114 * 32 + 16, 104 * 32 - 5)),
            (3, (114 * 32 + 16, 104 * 32 + 37)),
        ] {
            v.doors[0].place.facing = facing;
            v.doors[0].state = DoorState::Opening;
            assert_eq!(
                v.garage_camera_target(pos.0, pos.1, 2),
                Some((target.0 << 16, target.1 << 16))
            );
        }
        assert_eq!(v.garage_camera_target(pos.0, pos.1, 1), None);
        // Past the radius the view eases in: halfway to the door's mouth,
        // and the road guide shows a little further out.
        v.doors[0].place.facing = 1;
        let far = (117_i64 * 32 + 8) << 16;
        let mouth = ((114_i64 * 32 + 37) << 16, (104_i64 * 32 + 16) << 16);
        assert_eq!(
            v.garage_camera_target(far, pos.1, 2),
            Some(((far + mouth.0) / 2, (pos.1 + mouth.1) / 2))
        );
        assert_eq!(v.garage_camera_target((120_i64 * 32) << 16, pos.1, 2), None);
        let guide = v.garage_guide((118_i64 * 32) << 16, pos.1, 2).unwrap();
        assert_eq!((guide.at, guide.out, guide.turn), (mouth, (1, 0), 256));
        assert_eq!(v.garage_guide((119_i64 * 32) << 16, pos.1, 2), None);
    }

    #[test]
    fn the_door_opens_for_him_in_a_car_and_shuts_behind_him() {
        let mut v = vm(&format!(
            "{DOOR_191}0 DOOR_ON 191 0 0 0 0\n1 DONOWT 0 0 0 0 0\n-1\n"
        ));
        // On foot beside it: it stays shut.
        let mut w = Fake {
            block: Some((115, 104)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 3);
        assert!(v.doors[0].on);
        assert_eq!(v.doors[0].state, DoorState::Shut, "only for a car");
        // In a car, two blocks off: it opens, a frame every 15.
        w.car = Some(18);
        w.block = Some((116, 104));
        frames(&mut v, &mut w, 1);
        assert_eq!(v.doors[0].state, DoorState::Opening);
        assert_eq!(w.doors, vec!["field", "wall false"]);
        frames(&mut v, &mut w, 15);
        assert_eq!(v.doors[0].frame, 1);
        frames(&mut v, &mut w, 15 * 6 - 1);
        assert_eq!(v.doors[0].state, DoorState::Opening);
        frames(&mut v, &mut w, 1);
        assert_eq!((v.doors[0].state, v.doors[0].frame), (DoorState::Open, 7));
        assert_eq!(w.doors.last().map(String::as_str), Some("sound"));
        // Three blocks in, out of its range but in the doorway: it stays.
        w.block = Some((111, 104));
        frames(&mut v, &mut w, 5);
        assert_eq!(v.doors[0].state, DoorState::Open);
        // Gone: it shuts, the wall back at once, the frames run backwards.
        w.block = Some((120, 104));
        frames(&mut v, &mut w, 1);
        assert_eq!(
            (v.doors[0].state, v.doors[0].frame),
            (DoorState::Closing, 7)
        );
        assert_eq!(w.doors.last().map(String::as_str), Some("wall true"));
        frames(&mut v, &mut w, 15 * 7);
        assert_eq!((v.doors[0].state, v.doors[0].frame), (DoorState::Shut, 0));
    }

    #[test]
    fn add_a_life_advances_from_11022_to_reset_kf() {
        let mut v = vm("-1\n11022 ADD_A_LIFE 0 0 -1 -1 0\n11023 RESET_KF 0 0 -1 -1 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert_eq!(w.lives, 1);
        assert_eq!(on(&v), (11023, "RESET_KF"));
    }

    /// A NYC-shaped kill frenzy on trigger 1 at (10, 10): 1000
    /// points before `SURVIVE 400` runs out, 20000 for it. Trigger 2 at
    /// (50, 50) is a job's `RESET`.
    const FRENZY: &str = "1 1 (10,10,4) TRIGGER 100 0\n2 1 (50,50,4) TRIGGER 200 0\n-1\n\
        0 DONOWT 0 0 0 0 0\n\
        100 DISABLE 1 0 0 0 0\n101 KF_PROCESS 0 0 -1 -1 0\n\
        102 FRENZY_BRIEF 0 0 0 16 1426\n103 FRENZY_SET 110 0 0 0 0\n\
        104 KICKSTART 110 0 -1 -1 0\n105 KICKSTART 120 -1 -1 -1 0\n\
        110 FRENZY_CHECK 1000 0 110 0 20000\n111 MESSAGE_BRIEF 0 0 0 0 4000\n\
        112 STOP_FRENZY 0 0 0 0 0\n113 RESET_KF 0 -1 -1 0 0\n\
        120 SURVIVE 0 0 0 400 0\n121 MESSAGE_BRIEF 0 0 0 0 2504\n\
        122 STOP_FRENZY 0 0 0 0 0\n123 RESET_KF 0 -1 -1 0 0\n\
        200 RESET 0 -1 -1 0 0\n-1\n";

    #[test]
    fn a_frenzy_survives_reset_and_is_won_by_points_since_frenzy_set() {
        let mut v = vm(FRENZY);
        let mut w = Fake {
            block: Some((10, 10)),
            score: 5000,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 8);
        assert_eq!(
            jobs(&v),
            vec![(5, 110, "FRENZY_CHECK"), (6, 120, "SURVIVE")],
            "the checker and the clock, kicked off"
        );
        assert!(v.procs[5].keep == 2 && v.procs[6].keep == 2, "inherited");
        assert_eq!(v.cmds[v.cmd_index(110)].p[3], 5000, "FRENZY_SET's base");
        assert_eq!(
            v.drain_briefs(),
            vec![Brief::Box {
                icon: BriefKind::Skull,
                key: 1426
            }]
        );
        // A job's RESET spares keep class 2.
        w.block = Some((50, 50));
        frames(&mut v, &mut w, 1);
        assert_eq!(
            jobs(&v),
            vec![(5, 110, "FRENZY_CHECK"), (6, 120, "SURVIVE")]
        );
        // 999 points is short; 1000 wins.
        w.score = 5999;
        frames(&mut v, &mut w, 1);
        assert_eq!(jobs(&v)[0], (5, 110, "FRENZY_CHECK"));
        w.score = 6000;
        frames(&mut v, &mut w, 1);
        assert_eq!(w.paid, vec![20000]);
        assert_eq!(w.voices, vec![crate::audio::voice::FRENZY_PASSED]);
        frames(&mut v, &mut w, 3);
        assert!(jobs(&v).is_empty(), "RESET_KF ended the clock, then itself");
        assert_eq!(w.endless_stopped, 1);
        assert_eq!(v.drain_briefs(), vec![Brief::Big { key: 4000 }]);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled, "one go");
    }

    #[test]
    fn the_mission_complete_and_failed_cards_are_spoken_and_others_are_not() {
        use crate::audio::voice;
        let mut v = vm(
            "-1\n0 MESSAGE_BRIEF 0 0 0 0 2500\n1 MESSAGE_BRIEF 0 0 0 0 2501\n\
            2 MESSAGE_BRIEF 0 0 0 0 2503\n3 MESSAGE_BRIEF 0 0 0 0 2504\n-1\n",
        );
        let mut w = Fake::default();
        frames(&mut v, &mut w, 4);
        assert_eq!(
            w.voices,
            vec![
                voice::MISSION_COMPLETE,
                voice::MISSION_FAILED,
                voice::FRENZY_FAILED
            ]
        );
    }

    #[test]
    fn a_frenzy_lost_on_time_says_so_and_never_pays() {
        let mut v = vm(FRENZY);
        let mut w = Fake {
            block: Some((10, 10)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 8 + 401 + 3);
        assert!(jobs(&v).is_empty(), "RESET_KF ended the checker");
        assert!(w.paid.is_empty());
        assert_eq!(w.voices, vec![crate::audio::voice::FRENZY_FAILED]);
        assert_eq!(w.endless_stopped, 1);
    }

    #[test]
    fn the_frenzy_clocks_are_set_in_frames_and_only_the_timed_one_speaks() {
        let mut v = vm("1 1 (10,10,4) TRIGGER 100 0\n-1\n0 DONOWT 0 0 0 0 0\n\
            100 KF_BRIEF_TIMED 0 0 0 100 3502\n101 KF_BRIEF_GENERAL 0 0 0 90 3502\n\
            102 KF_CANCEL_BRIEFING 0 0 0 0 0\n103 KF_CANCEL_GENERAL 0 -1 0 0 0\n-1\n");
        let mut w = Fake {
            block: Some((10, 10)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 4);
        assert_eq!(w.kf_clocks, vec![(0, 2500), (1, 2250), (0, -1), (1, -1)]);
        assert_eq!(w.voices, vec![crate::audio::voice::FRENZY]);
        assert!(v.drain_briefs().is_empty(), "their dots are not shown");
        assert!(w.paid.is_empty(), "p5 is the dots' key, not a payout");
        assert!(jobs(&v).is_empty());
    }

    #[test]
    fn a_frenzy_trigger_is_lost_while_a_job_runs() {
        let script = "10 1 (50,50,4) TELEPHONE 0 0\n20 1 (50,50,4) MPHONES 100 3\n\
            22 1 (60,60,4) TRIGGER 300 0\n23 1 (70,70,4) TRIGGER 400 0\n-1\n\
            0 DONOWT 0 0 0 0 0\n100 MPHONE 10 0 1 30 0\n101 SURVIVE 0 -1 0 1000 0\n\
            300 DISABLE 22 0 0 0 0\n301 KICKSTART 302 303 -1 -1 0\n\
            302 DONOWT 0 0 0 0 0\n303 KF_PROCESS 0 0 -1 -1 0\n\
            304 SURVIVE 0 -1 0 1000 0\n400 SURVIVE 0 -1 0 1000 0\n-1\n";
        let mut v = vm(script);
        assert!(v.frenzy_line(300), "through KICKSTART's p2");
        assert!(!v.frenzy_line(400) && !v.frenzy_line(100));
        // No job yet: the frenzy starts.
        let mut free = vm(script);
        let mut w = Fake {
            block: Some((60, 60)),
            ..Fake::default()
        };
        frames(&mut free, &mut w, 4);
        assert!(!free.mission_active());
        assert!(jobs(&free).contains(&(4, 304, "SURVIVE")));
        // He answers the phone: a job runs.
        let mut w = Fake {
            block: Some((50, 50)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 3);
        assert_eq!(jobs(&v), vec![(4, 101, "SURVIVE")]);
        assert!(v.mission_active());
        // The frenzy's trigger is used up, and nothing of it runs.
        w.block = Some((60, 60));
        frames(&mut v, &mut w, 2);
        assert_eq!(jobs(&v), vec![(4, 101, "SURVIVE")]);
        assert_eq!(v.triggers[1].state, TriggerState::Disabled);
        // Another trigger still starts.
        w.block = Some((70, 70));
        frames(&mut v, &mut w, 1);
        assert_eq!(jobs(&v), vec![(4, 101, "SURVIVE"), (5, 400, "SURVIVE")]);
        // Once the job is over, the lost frenzy stays lost.
        frames(&mut v, &mut w, 1000);
        assert!(!v.mission_active());
        w.block = Some((60, 60));
        frames(&mut v, &mut w, 2);
        assert!(!jobs(&v).iter().any(|j| j.1 >= 300 && j.1 < 400));
    }

    /// NYC's 197 and MIAMI's tank, 7100: each `CARTRIGGER`
    /// starts its line once he is at the wheel of its car, wherever that
    /// is, and the line takes the trigger away.
    #[test]
    fn a_cartrigger_starts_its_line_when_he_drives_its_car() {
        let mut v = vm(
            "196 1 (101,158,4) PARKED 29 768\n3000 1 (15872,8384,256) PARKED_PIXELS 37 768\n\
             197 1 (101,158,4) CARTRIGGER 3000 196\n7100 1 (0,0,0) CARTRIGGER 600 3000\n-1\n\
             0 DONOWT 0 0 0 0 0\n600 DISABLE 7100 0 0 0 0\n601 SURVIVE 0 -1 0 1000 0\n\
             3000 DISABLE 197 0 0 0 0\n3001 SURVIVE 0 -1 0 1000 0\n-1\n",
        );
        let mut w = Fake {
            block: Some((200, 200)),
            ..Fake::default()
        };
        v.place_parked(&mut w);
        assert_eq!((w.made[0].model, w.made[0].block), (29, [101, 158, 4]));
        assert_eq!((w.made[1].model, w.made[1].block), (37, [248, 131, 4]));
        let (car, tank) = (w.made[0].handle, w.made[1].handle);
        // On foot, or in some other car: nothing.
        frames(&mut v, &mut w, 3);
        w.driving = Some(1);
        frames(&mut v, &mut w, 3);
        assert!(jobs(&v).is_empty());
        // At the tank's wheel, far from where it stood.
        w.driving = Some(tank);
        frames(&mut v, &mut w, 3);
        assert_eq!(jobs(&v), vec![(4, 601, "SURVIVE")]);
        assert_eq!(v.triggers[1].state, TriggerState::Disabled);
        assert_eq!(v.triggers[0].state, TriggerState::Armed);
        w.driving = Some(car);
        frames(&mut v, &mut w, 3);
        assert_eq!(jobs(&v), vec![(4, 601, "SURVIVE"), (5, 3001, "SURVIVE")]);
        assert_eq!(v.triggers[0].state, TriggerState::Disabled);
    }

    #[test]
    fn nyc_opens_door_267_and_starts_survive_while_it_moves() {
        let mut v = vm("267 (40,76,3) DOOR 0 11 7\n-1\n\
            2548 DOOR_ON 267 0 0 0 0\n2549 OPEN_DOOR 267 0 0 0 0\n\
            2550 SURVIVE 0 0 0 5 0\n2551 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert!(v.doors[0].on);
        assert!(w.doors.is_empty());
        frames(&mut v, &mut w, 1);
        assert_eq!(w.doors, ["field", "wall false"]);
        assert_eq!(on(&v), (2550, "SURVIVE"));
        frames(&mut v, &mut w, 6);
        assert_eq!(on(&v), (2551, "DONOWT"));
        assert_eq!(v.doors[0].state, DoorState::Opening);
    }

    #[test]
    fn open_door_restarts_from_every_state_and_leaves_automatic_operation_off() {
        for state in [
            DoorState::Shut,
            DoorState::Opening,
            DoorState::Open,
            DoorState::Closing,
        ] {
            let mut v = vm("1 (40,76,3) DOOR 0 11 7\n2 (10,10,3) BARRIER 2 4 0\n\
                3 (0,0,0) COUNTER 1 0\n-1\n0 OPEN_DOOR 3 2 -1 0 30\n\
                1 END 0 0 0 0 0\n2 DONOWT 0 0 0 0 0\n-1\n");
            let mut w = Fake::default();
            v.doors[1].state = state;
            v.doors[1].frame = 2;
            frames(&mut v, &mut w, 1);
            assert_eq!(on(&v), (2, "DONOWT"));
            assert_eq!(w.paid, [30]);
            assert_eq!(w.doors, ["field", "wall false"]);
            assert_eq!(v.doors[0].state, DoorState::Shut);
            assert!(!v.doors[1].on);
            assert_eq!(
                (v.doors[1].state, v.doors[1].frame),
                (DoorState::Opening, 0)
            );
            frames(&mut v, &mut w, 3 * usize::from(DOOR_FRAME_DELAY));
            assert_eq!((v.doors[1].state, v.doors[1].frame), (DoorState::Open, 3));
            assert_eq!(w.paid, [30]);
        }
    }

    #[test]
    fn open_door_branches_on_the_handle_and_stops_at_an_absent_label() {
        let mut v = vm("267 (40,76,3) DOOR 0 11 7\n1 (0,0,0) COUNTER -1 0\n\
            2 (0,0,0) COUNTER 18 0\n-1\n0 OPEN_DOOR 1 -1 2 0 10\n\
            2 OPEN_DOOR 2 3 -1 0 20\n3 OPEN_DOOR 999 -1 -1 0 40\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (2, "OPEN_DOOR"));
        assert!(w.paid.is_empty());
        frames(&mut v, &mut w, 3);
        assert_eq!(on(&v), (3, "OPEN_DOOR"));
        assert_eq!(w.paid, [20]);
        assert!(w.doors.is_empty());
    }

    #[test]
    fn close_door_shuts_it_whatever_it_was_doing_and_pays() {
        let mut v = vm(&format!(
            "{DOOR_191}0 CLOSE_DOOR 191 0 0 0 5\n1 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert_eq!(v.doors[0].state, DoorState::Closing, "even from shut");
        assert_eq!(w.paid, vec![5]);
        assert_eq!(on(&v), (1, "DONOWT"));
        frames(&mut v, &mut w, 15 * 7);
        assert_eq!(v.doors[0].state, DoorState::Shut);
    }

    #[test]
    fn older_checkpoint_adds_its_gate_once_and_keeps_the_existing_door_handle() {
        let mut v = vm("1 (10,10,3) DOOR 0 11 7\n2 (30,30,3) BARRIER 0 4 0\n-1\n\
            0 CLOSE_DOOR 2 0 -1 0 5\n1 DONOWT 0 0 0 0 0\n-1\n");
        v.doors.truncate(1);
        v.decls[1].handle = -1;
        let mut w = Fake::default();
        v.restore_gate_records(&mut w);
        let builds = w.doors.clone();
        v.restore_gate_records(&mut w);
        assert_eq!(w.doors, builds);
        assert_eq!(v.doors.len(), 2);
        assert_eq!((v.decls[0].handle, v.decls[1].handle), (0, 1));
        frames(&mut v, &mut w, 1);
        assert_eq!(v.doors[1].state, DoorState::Closing);
        assert_eq!(v.doors[0].state, DoorState::Shut);
        assert_eq!(w.paid, vec![5]);
    }

    #[test]
    fn close_door_uses_the_gate_animation_and_branches_on_a_missing_door() {
        let mut v = vm("3872 1 (61,195,3) BARRIER 2 4 0\n\
            117 1 (65,155,3) SPECIFIC_DOOR 2 4 8 116 -1\n\
            50 (10,10,3) COUNTER 0 0\n-1\n\
            0 CLOSE_DOOR 3872 1 -1 0 10\n1 CLOSE_DOOR 117 2 -1 0 20\n\
            2 CLOSE_DOOR 50 -1 3 0 40\n3 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        let gate = &v.doors[0];
        assert_eq!((gate.first, gate.frame, gate.place.lid), (0, 3, 0));
        let garage = &v.doors[1];
        assert_eq!((garage.first, garage.frame, garage.place.lid), (4, 7, 8));
        assert_eq!(w.paid, vec![10, 20]);
        assert_eq!(on(&v), (3, "DONOWT"));
        frames(&mut v, &mut w, 3 * usize::from(DOOR_FRAME_DELAY));
        assert_eq!((v.doors[0].state, v.doors[0].frame), (DoorState::Shut, 0));
        assert_eq!(v.doors[1].state, DoorState::Closing);
    }

    #[test]
    fn speech_brief_shows_its_text_by_the_talk_icon() {
        let mut v = vm("-1\n0 SPEECH_BRIEF 0 0 0 0 1004\n1 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert_eq!(
            v.drain_briefs(),
            vec![Brief::Box {
                icon: BriefKind::Talk,
                key: 1004
            }]
        );
        assert!(w.paid.is_empty());
    }

    #[test]
    fn park_takes_the_car_in_and_pays_once_he_is_out() {
        let mut v = vm(&format!(
            "{}189 (167,97,4) FUTURECAR 18 256\n-1\n\
             0 PARKED_ON 189 0 0 0 0\n1 PARK 191 0 0 3 20000\n2 DONOWT 0 0 0 0 0\n-1\n",
            DOOR_191.trim_end_matches("-1\n")
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        assert_eq!(on(&v), (1, "PARK"), "not in a car: it waits");
        // At the wheel of car 189, still out by the car park.
        w.driving = Some(7000);
        w.in_car = Some(18);
        frames(&mut v, &mut w, 3);
        assert!(w.parked.is_empty());
        // Into the door's block, coming in westwards: x below 114 * 64 + 32.
        w.made[0].at = (7330 << 16, 6688 << 16);
        frames(&mut v, &mut w, 1);
        assert!(w.parked.is_empty(), "not far enough in");
        w.made[0].at = (7327 << 16, 6688 << 16);
        frames(&mut v, &mut w, 1);
        assert_eq!(w.parked, vec!["out at (7370,6688) facing 256"]);
        assert!(w.paid.is_empty());
        frames(&mut v, &mut w, 1);
        assert_eq!(v.doors[0].state, DoorState::Closing);
        assert_eq!(w.paid, vec![20000]);
        assert_eq!(on(&v), (2, "DONOWT"));
        assert_eq!(w.parked.last().map(String::as_str), Some("unmark 7000"));
        // The queue's clock has moved on past this frame: 11 frames.
        frames(&mut v, &mut w, 10);
        assert_eq!(w.parked.last().map(String::as_str), Some("unmark 7000"));
        frames(&mut v, &mut w, 1);
        assert_eq!(w.parked.last().map(String::as_str), Some("remove 7000"));
    }

    #[test]
    fn park_delivers_to_the_named_specific_door_or_barrier() {
        for (gate, last_frame) in [("SPECIFIC_DOOR 1 11 7 189 -1", 7), ("BARRIER 1 4 0", 3)] {
            let mut v = vm(&format!(
                "1 (10,10,3) DOOR 0 11 7\n2 (114,104,3) {gate}\n\
                 189 (114,104,4) FUTURECAR 18 0\n-1\n\
                 0 PARKED_ON 189 0 0 0 0\n1 PARK 2 3 0 3 25\n\
                 2 DONOWT 0 0 0 0 0\n3 DONOWT 0 0 0 0 0\n-1\n"
            ));
            let mut w = Fake::default();
            frames(&mut v, &mut w, 1);
            w.driving = Some(w.made[0].handle);
            w.in_car = Some(18);
            w.made[0].at = (7327 << 16, 6688 << 16);
            frames(&mut v, &mut w, 3);
            assert_eq!(on(&v), (3, "DONOWT"));
            assert_eq!(v.doors[0].state, DoorState::Shut);
            assert_eq!(
                (v.doors[1].state, v.doors[1].frame),
                (DoorState::Closing, last_frame)
            );
            assert_eq!(w.parked, ["out at (7370,6688) facing 256", "unmark 7000"]);
            assert_eq!(w.paid, [25]);
        }
    }

    #[test]
    fn park_inside_reads_each_side() {
        let door = (114 * 64, 104 * 64);
        let mid = (114 * 64 + 32, 104 * 64 + 32);
        // Westwards (3): past the door's line by half a car.
        assert!(park_inside(3, (door.0 + 31, mid.1), 62, door));
        assert!(!park_inside(3, (door.0 + 32, mid.1), 62, door));
        assert!(
            !park_inside(3, (door.0 + 31, mid.1), 130, door),
            "a long car needs 64"
        );
        assert!(
            !park_inside(3, (door.0 - 3 * 64, mid.1), 62, door),
            "3 blocks past"
        );
        assert!(
            !park_inside(3, (door.0 + 31, door.1 + 65), 62, door),
            "off its line"
        );
        // Eastwards (1), northwards (0), southwards (2).
        assert!(park_inside(1, (door.0 + 33, mid.1), 62, door));
        assert!(park_inside(0, (mid.0, door.1 + 31), 62, door));
        assert!(park_inside(2, (mid.0, door.1 + 33), 62, door));
    }

    #[test]
    fn kill_car_takes_the_car_away_unless_he_drives_it_and_it_counts_as_gone() {
        // [1]'s `5270 PLAYER_ARE_BOTH_ONSCREEN 485 5269 0` then `5271
        // KILL_CAR 485`.
        let mut v = vm(&format!(
            "{CAR_189}0 PARKED_ON 189 0 0 0 0\n1 KILL_CAR 189 0 0 0 30\n\
             2 IS_GOAL_DEAD 189 3 2 0 0\n3 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert_eq!(w.parked, vec!["remove 7000"]);
        assert_eq!(w.paid, vec![30]);
        assert_eq!(v.decls[0].kind, Some(DeclKind::Car), "still bound");
        w.made[0].health = 0; // The world finds it gone.
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (3, "DONOWT"));
        // At his wheel it stays.
        let mut v = vm(&format!(
            "{CAR_189}0 PARKED_ON 189 0 0 0 0\n1 KILL_CAR 189 0 0 0 30\n2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake {
            driving: Some(7000),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        assert!(w.parked.is_empty());
        assert_eq!((w.paid.as_slice(), on(&v)), (&[30][..], (2, "DONOWT")));
        // An unmade car: nothing to take, it still moves on.
        let mut v = vm(&format!(
            "{CAR_189}0 KILL_CAR 189 0 0 0 0\n1 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert!(w.parked.is_empty());
        assert_eq!(on(&v), (1, "DONOWT"));
    }

    #[test]
    fn freeup_car_lets_the_car_go_and_keeps_it_bound() {
        // [2]'s `7311 FREEUP_CAR 319`, still watched by `IS_GOAL_DEAD`.
        let mut v = vm(&format!(
            "{CAR_189}0 PARKED_ON 189 0 0 0 0\n1 FREEUP_CAR 189 0 0 0 10\n2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 2);
        assert_eq!(w.parked, vec!["unmark 7000"]);
        assert_eq!(w.paid, vec![10]);
        assert_eq!(v.decls[0].kind, Some(DeclKind::Car));
        assert_eq!(on(&v), (2, "DONOWT"));
    }

    #[test]
    fn player_are_both_onscreen_is_general_onscreen_of_a_car() {
        let mut v = vm(&format!(
            "{CAR_189}0 PARKED_ON 189 0 0 0 0\n1 PLAYER_ARE_BOTH_ONSCREEN 189 2 1 0 0\n\
             2 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake {
            block: Some((10, 10)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 3);
        assert_eq!(on(&v), (1, "PLAYER_ARE_BOTH_ONSCREEN"));
        w.block = Some((167, 97));
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (2, "DONOWT"));
    }

    #[test]
    fn hell_on_makes_a_model_3_bike_with_its_rider_and_hells_stand_from_the_start() {
        // [1]'s `221 (…) FUTURECAR 41 0` named by HELL_ON; [2]'s `273 HELLS
        // 41 256`, a parked bike.
        let mut v = vm(
            "221 (167,97,4) FUTURECAR 41 0\n273 (20,30,4) HELLS 41 256\n-1\n\
             0 HELL_ON 221 1 2 0 0\n1 DONOWT 0 0 0 0 0\n2 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake::default();
        v.place_parked(&mut w);
        assert_eq!(w.made.len(), 1);
        assert_eq!((w.made[0].model, w.made[0].block), (41, [20, 30, 4]));
        assert_eq!(v.decls[1].kind, Some(DeclKind::Car));
        frames(&mut v, &mut w, 1);
        assert_eq!(w.made[1].model, HELL_MODEL);
        assert_eq!(w.drivers_in, vec![7001]);
        assert_eq!(on(&v), (1, "DONOWT"));
        // No room for it: p3.
        let mut v = vm("221 (167,97,4) FUTURECAR 41 0\n-1\n\
             0 HELL_ON 221 1 2 0 0\n1 DONOWT 0 0 0 0 0\n2 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake {
            no_room: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (2, "DONOWT"));
    }

    #[test]
    fn a_gun_trig_fires_on_a_shot_from_inside_its_square_only() {
        // DOSBox-X: standing in it, or shooting from a block outside, does
        // nothing; a shot from its edge block fires it.
        let mut v = vm("20 (60,128,4) GUN_TRIG 300 2\n-1\n\
             0 DONOWT 0 0 0 0 0\n300 DONOWT 0 -1 0 0 0\n-1\n");
        let mut w = Fake {
            block: Some((63, 128)),
            fired: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        assert!(jobs(&v).is_empty(), "three blocks off");
        w.block = Some((62, 128));
        w.fired = false;
        frames(&mut v, &mut w, 2);
        assert!(jobs(&v).is_empty(), "in it, no shot");
        w.fired = true;
        frames(&mut v, &mut w, 1);
        assert_eq!(jobs(&v), vec![(4, 300, "DONOWT")]);
    }

    /// [2]'s bag job: `241 (12992,5184,192) FUTURE 47 0`.
    const BAG_DECLS: &str = "241 (12992,5184,192) FUTURE 47 0\n240 (0,0,0) FUTURE 41 0\n-1\n";

    #[test]
    fn drop_on_ignores_the_futures_turn() {
        let mut v = vm("41 (8000,8328,256) FUTURE 40 256\n-1\n\
             0 DROP_ON 41 0 0 0 0\n1 DONOWT 0 0 0 0 0\n-1\n");
        frames(&mut v, &mut Fake::default(), 1);
        assert_eq!((v.drops[0].object, v.drops[0].turn), (40, 0));
    }

    #[test]
    fn drop_on_puts_the_object_half_a_block_in_and_kill_drop_takes_it_away() {
        let mut v = vm(&format!(
            "{BAG_DECLS}0 DROP_ON 241 0 0 0 20\n1 KILL_DROP 241 0 9 0 50\n\
             2 KILL_DROP 240 3 4 0 0\n3 DONOWT 0 0 0 0 0\n4 DROP_ON 241 0 0 0 0\n\
             5 DONOWT 0 0 0 0 0\n9 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        assert_eq!(
            v.drops,
            vec![DropOff {
                label: 241,
                at: [13024, 5216, 192],
                object: 47,
                turn: 0,
                gone: false,
            }]
        );
        assert_eq!(w.paid, vec![20]);
        frames(&mut v, &mut w, 1);
        assert!(v.drops[0].gone);
        assert_eq!(w.paid, vec![20], "KILL_DROP pays nothing");
        // None put down for 240: p3.
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (4, "DROP_ON"));
        frames(&mut v, &mut w, 1);
        assert_eq!(v.drops.len(), 1, "the same one, back");
        assert!(!v.drops[0].gone);
    }

    /// San Andreas [102]'s job at 330, as in GTA's script: the object
    /// stands at the `FUTURE`'s exact pixels, turned by p4 and not by the
    /// `FUTURE`'s 768 (DOSBox-X), and he walks onto it.
    #[test]
    fn makeobj_puts_the_future_object_at_its_pixels_turned_by_p4() {
        let mut v = vm("122 (9670,7075,256) FUTURE 41 768\n-1\n\
            330 MAKEOBJ 122 0 0 0 7\n332 ARROW 122 0 0 0 0\n\
            333 LOCATE 122 0 0 0 16\n335 KILL_OBJ 122 0 0 0 1000\n\
            336 MAKEOBJ 122 0 0 256 0\n337 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake {
            at: Some((9696, 7200)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 1);
        let made = MissionObject {
            label: 122,
            at: [9670, 7075, 256],
            object: 41,
            turn: 0,
            gone: false,
        };
        assert_eq!(v.objects, vec![made]);
        assert!(v.drops.is_empty(), "no drop-off");
        assert_eq!(w.paid, vec![7]);
        frames(&mut v, &mut w, 3);
        assert_eq!(on(&v), (333, "LOCATE"), "not on it yet");
        w.at = Some((9670, 7075));
        frames(&mut v, &mut w, 2);
        assert!(v.objects[0].gone, "KILL_OBJ took it away");
        assert_eq!(w.paid, vec![7, 1000]);
        // Made again: the same record, back, keeping its first turn.
        frames(&mut v, &mut w, 1);
        assert_eq!(v.objects, vec![made]);
        assert_eq!(on(&v), (337, "DONOWT"));
    }

    #[test]
    fn makeobj_turns_by_p4_and_waits_on_anything_but_a_future() {
        let mut v = vm(
            "125 (6322,3410,128) FUTURE 41 256\n126 (1,2,4) DUMMY 0 0\n-1\n\
            1 MAKEOBJ 125 0 0 512 0\n2 MAKEOBJ 126 0 0 0 0\n3 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        assert_eq!(v.objects.len(), 1);
        assert_eq!(
            (v.objects[0].at, v.objects[0].turn),
            ([6322, 3410, 128], 512)
        );
        assert_eq!(on(&v), (2, "MAKEOBJ"), "a DUMMY is no FUTURE");
    }

    /// DOSBox-X: [102]'s object 122 still stood 15 s after a `RESET` that
    /// put the arrow out, its `FUTURE` unflagged.
    #[test]
    fn reset_leaves_makeobjs_object_standing() {
        let mut v = vm("122 (9670,7075,256) FUTURE 41 768\n-1\n\
            1 MAKEOBJ 122 0 0 0 0\n2 ARROW 122 0 0 0 0\n3 RESET 0 4 0 0 0\n\
            4 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 4);
        assert_eq!(on(&v), (4, "DONOWT"));
        assert!(v.arrow.is_none(), "RESET put the arrow out");
        assert_eq!(v.objects.len(), 1);
        assert!(!v.objects[0].gone, "but the object stands");
    }

    #[test]
    fn goto_dropoff_looks_every_eight_frames_and_times_out_after_p4_eights() {
        let script = format!(
            "{BAG_DECLS}0 DROP_ON 241 0 0 0 0\n1 GOTO_DROPOFF 241 2 3 4 500\n\
             2 DONOWT 0 0 0 0 0\n3 DONOWT 0 0 0 0 0\n-1\n"
        );
        // 16 pixels off on both axes is in.
        let mut v = vm(&script);
        let mut w = Fake {
            at: Some((13024 + 16, 5216 - 16)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 8);
        assert_eq!(on(&v), (1, "GOTO_DROPOFF"));
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (2, "DONOWT"));
        assert_eq!(w.paid, vec![500]);
        // 17 off never is; p4 of 4 is 32 frames.
        let mut v = vm(&script);
        let mut w = Fake {
            at: Some((13024 + 17, 5216)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 32);
        assert_eq!(on(&v), (1, "GOTO_DROPOFF"));
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (3, "DONOWT"));
        assert!(w.paid.is_empty());
    }

    #[test]
    fn obtain_and_throw_pay_and_move_on_at_once() {
        let mut v = vm("240 (0,0,0) FUTURE 41 0\n-1\n\
             0 OBTAIN 240 1 -1 0 0\n1 THROW 240 2 -1 242 50000\n2 KILL_OBJ 240 3 -1 0 0\n\
             3 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        assert_eq!(w.paid, vec![50000]);
        assert_eq!(on(&v), (3, "DONOWT"));
    }

    #[test]
    fn red_arrow_points_at_a_fixed_point_and_red_arrow_minus_one_puts_out_the_first() {
        // [1]'s `8130 RED_ARROW 304 -1 -1`.
        let mut v = vm(
            "304 1 (8207,5583,256) FUTUREPED 0 256\n305 (6400,6400,256) TARGET 0 0\n-1\n\
             0 ARROW 305 0 0 0 0\n1 RED_ARROW 304 0 0 0 0\n2 SURVIVE 0 0 0 3 0\n\
             3 RED_ARROW -1 0 0 0 0\n4 SURVIVE 0 0 0 3 0\n5 RED_ARROW_OFF 0 0 0 0 0\n\
             6 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake {
            block: Some((10, 10)),
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        let red = v.red_arrow.expect("up");
        assert_eq!(red.follows, Follows::Point);
        assert_eq!(
            red.target[..2],
            [8207 << 16, 5583 << 16],
            "a FUTUREPED not made: its own pixels"
        );
        assert!(red.at.is_some(), "placed each frame");
        assert!(v.arrow.is_some());
        frames(&mut v, &mut w, 5);
        assert!(v.arrow.is_none(), "RED_ARROW -1 puts out the first");
        assert!(v.red_arrow.is_some());
        frames(&mut v, &mut w, 5);
        assert_eq!(on(&v), (6, "DONOWT"));
        assert!(v.red_arrow.is_none());
    }

    #[test]
    fn do_repo_pays_when_he_drives_it_else_the_owner_walks_back_and_drives_off() {
        // [1]'s `405 PARKED_ON 189`, `420 SETUP_REPO 189 0 0 190`, `430
        // DO_REPO 189 0 0 200 15000`, the wait shortened.
        let mut v = vm(
            "189 (167,97,4) FUTURECAR 18 256\n190 (3616,7648,256) FUTUREPED 1 0\n-1\n\
             0 PARKED_ON 189 0 0 0 0\n1 SETUP_REPO 189 0 0 190 0\n\
             2 DO_REPO 189 0 0 3 15000\n3 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake {
            spawns_peds: true,
            ..Fake::default()
        };
        frames(&mut v, &mut w, 2);
        assert_eq!(v.decls[0].second, 190, "the owner in its turn");
        frames(&mut v, &mut w, 2);
        assert!(w.sent.is_empty());
        frames(&mut v, &mut w, 1);
        assert_eq!(v.cmds[2].p[3], 0, "counted down in the command");
        assert_eq!(w.sent, vec![(9001, [167 * 64 + 32, 97 * 64 + 32, 0])]);
        frames(&mut v, &mut w, 2);
        assert!(w.dummied.is_empty(), "not there yet");
        w.arrived.push(9001);
        frames(&mut v, &mut w, 1);
        assert_eq!(w.removed, vec![9001]);
        assert_eq!(
            (w.drivers_in.as_slice(), w.dummied.as_slice()),
            (&[7000][..], &[7000][..])
        );
        assert_eq!(v.seated_drivers.get(&190), Some(&7000));
        // He takes it back: paid.
        w.driving = Some(7000);
        frames(&mut v, &mut w, 1);
        assert_eq!(on(&v), (3, "DONOWT"));
        assert_eq!(w.paid, vec![15000]);
    }

    #[test]
    fn drops_and_the_red_arrow_change_the_hash() {
        let hash = |v: &Vm| {
            let mut h = crate::hash::StateHasher::default();
            v.sim_hash(&mut h);
            h.finish()
        };
        let mut v = vm(&format!(
            "{BAG_DECLS}0 DROP_ON 241 0 0 0 0\n1 DONOWT 0 0 0 0 0\n-1\n"
        ));
        let before = hash(&v);
        let mut w = Fake::default();
        frames(&mut v, &mut w, 1);
        let dropped = hash(&v);
        assert_ne!(before, dropped);
        v.red_arrow = Some(Arrow {
            follows: Follows::Point,
            target: [0; 3],
            ease: 0,
            at: None,
            from: (0, 0),
        });
        assert_ne!(dropped, hash(&v));
    }

    #[test]
    fn ped_police_dresses_made_ped_pays_p5_and_takes_p2_and_never_p3() {
        let mut v = vm("158 (8224,9056,256) FUTUREPED 0 512\n\
             85 (128,141,4) PLAYER 0 0\n\
             159 (8224,9056,256) FUTUREPED 0 512\n-1\n\
             0 PED_ON 158 0 0 33 0\n1 PED_POLICE 158 2 3 0 40\n\
             2 PED_POLICE 159 4 5 0 10\n3 DONOWT 0 0 0 0 0\n\
             4 PED_POLICE 85 6 7 0 5\n5 DONOWT 0 0 0 0 0\n\
             6 PED_ON 159 0 0 0 0\n7 PED_POLICE 159 8 9 0 3\n\
             8 DONOWT 0 0 0 0 0\n9 DONOWT 0 0 0 0 0\n-1\n");
        let mut w = Fake {
            spawns_peds: true,
            dead_peds: vec![9002],
            ..Fake::default()
        };
        // PED_ON 158, then PED_POLICE 158 -> dresses 9001, pays 40, takes p2 (2).
        frames(&mut v, &mut w, 2);
        assert_eq!(w.police, vec![9001]);
        assert_eq!(w.paid, vec![40]);
        assert_eq!(on(&v), (2, "PED_POLICE"));
        // Unspawned 159, PLAYER 85, and dead 159 (9002) -> no ped_police, pays p5, takes p2.
        frames(&mut v, &mut w, 4);
        assert_eq!(w.police, vec![9001]);
        assert_eq!(w.paid, vec![40, 10, 5, 3]);
        assert_eq!(on(&v), (8, "DONOWT"));
    }

    #[test]
    fn ped_police_on_seated_driver_applies_when_driver_exits_and_reset_clears_it() {
        // [103]'s 4810..4862 sequence: CAR_ON -> GET_DRIVER_INFO -> PED_POLICE -> PED_OUT_OF_CAR.
        let mut v = vm(
            "1272 (225,120,4) FUTURECAR 4 768\n1274 (0,0,0) DUMMY 0 0\n-1\n\
             0 CAR_ON 1272 0 0 0 0\n1 GET_DRIVER_INFO 1272 0 1 1274 0\n\
             2 PED_POLICE 1274 0 0 0 25\n3 PED_OUT_OF_CAR 1272 4 5 0 15\n\
             4 DONOWT 0 0 0 0 0\n5 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        assert!(w.police.is_empty());
        assert_eq!(
            v.seated_police.iter().copied().collect::<Vec<_>>(),
            vec![7000]
        );
        assert_eq!(w.paid, vec![25]);
        frames(&mut v, &mut w, 1);
        assert_eq!(w.police, vec![9001]);
        assert!(v.seated_police.is_empty());
        assert_eq!(w.paid, vec![25, 15]);
        assert_eq!(on(&v), (4, "DONOWT"));

        // RESET clears pending seated_police for temporary cars.
        let mut v = vm(
            "1272 (225,120,4) FUTURECAR 4 768\n1274 (0,0,0) DUMMY 0 0\n-1\n\
             0 CAR_ON 1272 0 0 0 0\n1 GET_DRIVER_INFO 1272 0 1 1274 0\n\
             2 PED_POLICE 1274 0 0 0 0\n3 RESET 0 4 0 0 0\n4 DONOWT 0 0 0 0 0\n-1\n",
        );
        let mut w = Fake::default();
        frames(&mut v, &mut w, 3);
        assert!(!v.seated_police.is_empty());
        frames(&mut v, &mut w, 1);
        assert!(v.seated_police.is_empty());
    }

    #[test]
    fn object_decl_places_at_exact_pixels_survives_reset_and_is_removed_by_kill_cmds() {
        let hash = |v: &Vm| {
            let mut h = crate::hash::StateHasher::default();
            v.sim_hash(&mut h);
            h.finish()
        };
        let mut v = vm("200 (4576,12448,256) OBJECT 47 256\n\
             201 (4608,12512,256) OBJECT 6 0\n\
             202 (16384,12448,256) OBJECT 47 0\n\
             203 (4576,12448,500) OBJECT 47 0\n-1\n\
             0 LOCATE 200 1 9 1 16\n\
             1 RESET 0 2 0 0 0\n\
             2 KILL_OBJ 200 3 0 0 75\n\
             3 KILL_DROP 200 4 9 0 50\n\
             4 KILL_DROP 201 5 9 0 50\n\
             5 KILL_DROP 202 9 6 0 0\n\
             6 DONOWT 0 0 0 0 0\n\
             9 DONOWT 0 0 0 0 0\n-1\n");
        assert_eq!(
            v.objects,
            vec![
                MissionObject {
                    label: 200,
                    at: [4576, 12448, 256],
                    object: 47,
                    turn: 256,
                    gone: false,
                },
                MissionObject {
                    label: 201,
                    at: [4608, 12512, 256],
                    object: 6,
                    turn: 0,
                    gone: false,
                },
            ]
        );
        assert_eq!(v.decls[0].handle, 0);
        assert_eq!(v.decls[1].handle, 1);
        assert_eq!(v.decls[2].handle, -1, "x out of map");
        assert_eq!(v.decls[3].handle, -1, "z out of map");

        let mut w = Fake {
            at: Some((4576 + 15, 12448)),
            ..Fake::default()
        };
        // LOCATE 200 succeeds at exact pixels, then RESET leaves both OBJECTs alive.
        frames(&mut v, &mut w, 2);
        assert_eq!(on(&v), (2, "KILL_OBJ"));
        assert!(!v.objects[0].gone);
        assert!(!v.objects[1].gone);

        let before_kill = hash(&v);
        frames(&mut v, &mut w, 1);
        assert!(v.objects[0].gone);
        assert_eq!(w.paid, vec![75]);
        assert_ne!(hash(&v), before_kill);

        // KILL_DROP 200 still takes p2 unpaid after KILL_OBJ, KILL_DROP 201 takes p2,
        // and unplaced 202 takes p3.
        frames(&mut v, &mut w, 3);
        assert!(v.objects[1].gone);
        assert_eq!(w.paid, vec![75], "KILL_DROP pays nothing");
        assert_eq!(on(&v), (6, "DONOWT"));

        // Legacy checkpoint fallback rebuilds objects when skipped by serde.
        v.objects.clear();
        v.restore_objects();
        assert_eq!(v.objects.len(), 2);
        assert_eq!(v.objects[0].at, [4576, 12448, 256]);
    }
}
