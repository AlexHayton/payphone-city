//! The mission VM (M7): the `MISSION.INI` declaration/command tables, what
//! ppc-sim implements of each, and the interpreter itself ([`vm`]).
//!
//! Sources:
//! - AmiGTA1 (<https://github.com/angree/AmiGTA1>, MIT; `native/gta_script.c`
//!   and `native/gta_script_run.c`) documents the declaration kinds, commands,
//!   and world callbacks used across GTA's single-player scripts.
//! - Interoperability specification for `MISSION.INI` syntax, the 72
//!   declaration kinds and 150 command names (from the data-segment name
//!   tables and `MISSION.INI` files), and runtime behavior verified via
//!   DOSBox-X probes and RAM dumps (`docs/MISSION_OPCODES.md`,
//!   `docs/MISSION_VM.md`):
//!   - **Declarations**: 72 kinds. An unknown kind fails script loading.
//!   - **Commands**: 150 opcodes. Each line is read as its label, the name,
//!     and five numbers. An unknown command loads as an invalid opcode and
//!     halts execution if a process reaches it (never succeeding); the VM
//!     keeps that rule.
//!   - `DONOWT`, `DRIVEON` and the two `XXXX` entries are no-ops.
//!
//! [`Op`] and [`DeclKind`] keep the 1997 table order so RAM-dump probes and
//! mission coverage reports line up cleanly. London's executables carry a few
//! extra commands of their own (M11). `ppc-tool mission coverage` reports
//! what the scripts use and what ppc-sim implements.

pub mod crane;
pub mod vm;

pub use vm::{PhoneBank, Vm};

/// Names in the original's order: `enum`, its `ALL` table, `name` and the
/// lookup by name, which takes the first match as the original's search does.
macro_rules! name_table {
    ($(#[$meta:meta])* $ty:ident { $($variant:ident = $name:literal,)* }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[repr(u8)]
        #[derive(serde::Serialize,serde::Deserialize)]
        pub enum $ty {
            $($variant,)*
        }

        impl $ty {
            /// Every entry, in the original's order: `ALL[n].code() == n`.
            pub const ALL: &[$ty] = &[$($ty::$variant,)*];

            /// The original's number.
            pub const fn code(self) -> u8 {
                self as u8
            }

            /// As the script writes it.
            pub const fn name(self) -> &'static str {
                match self {
                    $($ty::$variant => $name,)*
                }
            }

            /// The entry the script's word names, if the original has it.
            pub fn from_name(word: &str) -> Option<$ty> {
                Self::ALL.iter().copied().find(|t| t.name() == word)
            }
        }
    };
}

name_table! {
    /// A `MISSION.INI` command opcode (150-entry table order from the
    /// data-segment name list and AmiGTA1 `native/gta_script.c`).
    Op {
        LocateStopped = "LOCATE_STOPPED",
        Destroy = "DESTROY",
        Answer = "ANSWER",
        Steal = "STEAL",
        Survive = "SURVIVE",
        Hunton = "HUNTON",
        Huntoff = "HUNTOFF",
        Driveon = "DRIVEON",
        Dummyon = "DUMMYON",
        Sendto = "SENDTO",
        End = "END",
        Makeobj = "MAKEOBJ",
        Explode = "EXPLODE",
        Obtain = "OBTAIN",
        Throw = "THROW",
        Brief = "BRIEF",
        Mphone = "MPHONE",
        Donowt = "DONOWT",
        Disable = "DISABLE",
        Enable = "ENABLE",
        Deccount = "DECCOUNT",
        Goto = "GOTO",
        Crane = "CRANE",
        Park = "PARK",
        Setbomb = "SETBOMB",
        Escort = "ESCORT",
        Arrow = "ARROW",
        LockDoor = "LOCK_DOOR",
        UnlockDoor = "UNLOCK_DOOR",
        ExplLast = "EXPL_LAST",
        DropOn = "DROP_ON",
        PedOn = "PED_ON",
        KillDrop = "KILL_DROP",
        CarOn = "CAR_ON",
        Armedmess = "ARMEDMESS",
        Disarmmess = "DISARMMESS",
        ArrowOff = "ARROW_OFF",
        PBrief = "P_BRIEF",
        PedSendto = "PED_SENDTO",
        WaitForPed = "WAIT_FOR_PED",
        PedBack = "PED_BACK",
        SetupRepo = "SETUP_REPO",
        DoRepo = "DO_REPO",
        KillObj = "KILL_OBJ",
        DoGta = "DO_GTA",
        MissionEnd = "MISSION_END",
        ExplodeCar = "EXPLODE_CAR",
        StartModel = "START_MODEL",
        DoModel = "DO_MODEL",
        ReturnControl = "RETURN_CONTROL",
        KillCar = "KILL_CAR",
        Arrowped = "ARROWPED",
        Arrowcar = "ARROWCAR",
        RemapPed = "REMAP_PED",
        RemapCar = "REMAP_CAR",
        AreBothOnscreen = "ARE_BOTH_ONSCREEN",
        ThrowToPoint = "THROW_TO_POINT",
        GotoDropoff = "GOTO_DROPOFF",
        ModelHunt = "MODEL_HUNT",
        ModelFuture = "MODEL_FUTURE",
        Startup = "STARTUP",
        CheckPedback = "CHECK_PEDBACK",
        StartHiredEsc = "START_HIRED_ESC",
        DummyOff = "DUMMY_OFF",
        PowerupOn = "POWERUP_ON",
        PlainExplBuilding = "PLAIN_EXPL_BUILDING",
        ChangeBlock = "CHANGE_BLOCK",
        ChangeType = "CHANGE_TYPE",
        PBriefTimed = "P_BRIEF_TIMED",
        ChangePedType = "CHANGE_PED_TYPE",
        DoorOn = "DOOR_ON",
        DoorOff = "DOOR_OFF",
        WreckCurrTrain = "WRECK_CURR_TRAIN",
        OpenDoor = "OPEN_DOOR",
        CloseDoor = "CLOSE_DOOR",
        PedOutOfCar = "PED_OUT_OF_CAR",
        BankRobbery = "BANK_ROBBERY",
        DelayCrime = "DELAY_CRIME",
        GetDriverInfo = "GET_DRIVER_INFO",
        KillPed = "KILL_PED",
        BankAlarmOn = "BANK_ALARM_ON",
        BankAlarmOff = "BANK_ALARM_OFF",
        GarageSend = "GARAGE_SEND",
        DummyDriveOn = "DUMMY_DRIVE_ON",
        PlayerAreBothOnscreen = "PLAYER_ARE_BOTH_ONSCREEN",
        CheckCar = "CHECK_CAR",
        WaitForPlayer = "WAIT_FOR_PLAYER",
        ExplPed = "EXPL_PED",
        ParkedOn = "PARKED_ON",
        Kickstart = "KICKSTART",
        IsPedInCar = "IS_PED_IN_CAR",
        CancelBriefing = "CANCEL_BRIEFING",
        FreezeTimed = "FREEZE_TIMED",
        FreezeEnter = "FREEZE_ENTER",
        UnfreezeEnter = "UNFREEZE_ENTER",
        ExplNoFire = "EXPL_NO_FIRE",
        KillProcess = "KILL_PROCESS",
        NextKick = "NEXT_KICK",
        KillSideProc = "KILL_SIDE_PROC",
        SetKilltrig = "SET_KILLTRIG",
        PowerupOff = "POWERUP_OFF",
        KillSpecProc = "KILL_SPEC_PROC",
        ScoreCheck = "SCORE_CHECK",
        FrenzySet = "FRENZY_SET",
        FrenzyCheck = "FRENZY_CHECK",
        IsGoalDead = "IS_GOAL_DEAD",
        GeneralOnscreen = "GENERAL_ONSCREEN",
        GetCarInfo = "GET_CAR_INFO",
        StartChopper = "START_CHOPPER",
        Locate = "LOCATE",
        SpeechBrief = "SPEECH_BRIEF",
        MobileBrief = "MOBILE_BRIEF",
        PixelCarOn = "PIXEL_CAR_ON",
        SetNoCollide = "SET_NO_COLLIDE",
        PedWeapon = "PED_WEAPON",
        FreeupCar = "FREEUP_CAR",
        MessageBrief = "MESSAGE_BRIEF",
        ParkedPixelsOn = "PARKED_PIXELS_ON",
        PedPolice = "PED_POLICE",
        DropWantedLevel = "DROP_WANTED_LEVEL",
        IsPedArrested = "IS_PED_ARRESTED",
        HellOn = "HELL_ON",
        Unused122 = "XXXX",
        Unused123 = "XXXX",
        SetPedSpeed = "SET_PED_SPEED",
        IsPlayerOnTrain = "IS_PLAYER_ON_TRAIN",
        WreckATrain = "WRECK_A_TRAIN",
        Inccount = "INCCOUNT",
        Compare = "COMPARE",
        Reset = "RESET",
        KeepThisProc = "KEEP_THIS_PROC",
        SetCollide = "SET_COLLIDE",
        DeadArrested = "DEAD_ARRESTED",
        IsPowerupDone = "IS_POWERUP_DONE",
        StopFrenzy = "STOP_FRENZY",
        FrenzyBrief = "FRENZY_BRIEF",
        AddALife = "ADD_A_LIFE",
        KfBriefTimed = "KF_BRIEF_TIMED",
        KfCancelBriefing = "KF_CANCEL_BRIEFING",
        KfBriefGeneral = "KF_BRIEF_GENERAL",
        KfCancelGeneral = "KF_CANCEL_GENERAL",
        KfProcess = "KF_PROCESS",
        ResetKf = "RESET_KF",
        WaitForPlayers = "WAIT_FOR_PLAYERS",
        RedArrow = "RED_ARROW",
        ResetWithBriefs = "RESET_WITH_BRIEFS",
        RedArrowOff = "RED_ARROW_OFF",
        IsATrainWrecked = "IS_A_TRAIN_WRECKED",
        IncHeads = "INC_HEADS",
        IsPedStunned = "IS_PED_STUNNED",
    }
}

name_table! {
    /// A `MISSION.INI` declaration kind (72-entry table order from the
    /// data-segment name list and AmiGTA1 `native/gta_script.c`).
    DeclKind {
        Car = "CAR",
        Ped = "PED",
        Object = "OBJECT",
        Player = "PLAYER",
        Driver = "DRIVER",
        Parked = "PARKED",
        Model = "MODEL",
        Telephone = "TELEPHONE",
        Trigger = "TRIGGER",
        Door = "DOOR",
        Target = "TARGET",
        Future = "FUTURE",
        Counter = "COUNTER",
        Crane = "CRANE",
        Clock = "CLOCK",
        Dummy = "DUMMY",
        Spray = "SPRAY",
        Barrier = "BARRIER",
        Escort = "ESCORT",
        Carbomb = "CARBOMB",
        Bombshop = "BOMBSHOP",
        Escorted = "ESCORTED",
        Stopped = "STOPPED",
        Init = "INIT",
        Futureped = "FUTUREPED",
        Cartrigger = "CARTRIGGER",
        Futuredrop = "FUTUREDROP",
        Hells = "HELLS",
        DriverPark = "DRIVER_PARK",
        Futurecar = "FUTURECAR",
        Onetrigger = "ONETRIGGER",
        ModelBarrier = "MODEL_BARRIER",
        MovingTrig = "MOVING_TRIG",
        SpecificBarr = "SPECIFIC_BARR",
        Mphones = "MPHONES",
        ModelDoor = "MODEL_DOOR",
        GtaDemand = "GTA_DEMAND",
        MyModel = "MY_MODEL",
        BombshopCost = "BOMBSHOP_COST",
        PhoneTogg = "PHONE_TOGG",
        SpecificDoor = "SPECIFIC_DOOR",
        TargetScore = "TARGET_SCORE",
        DumMissionTrig = "DUM_MISSION_TRIG",
        CorrectModTrig = "CORRECT_MOD_TRIG",
        CorrectCarTrig = "CORRECT_CAR_TRIG",
        ClockStart = "CLOCK_START",
        ClockStop = "CLOCK_STOP",
        MidpointMulti = "MIDPOINT_MULTI",
        MidMultiSetup = "MID_MULTI_SETUP",
        FinalMulti = "FINAL_MULTI",
        Powerup = "POWERUP",
        BlockInfo = "BLOCK_INFO",
        SpecificDoorBomb = "SPECIFIC_DOOR_BOMB",
        MovingTrigHired = "MOVING_TRIG_HIRED",
        SetupSpeed = "SETUP_SPEED",
        CarbombTrig = "CARBOMB_TRIG",
        DamageTrig = "DAMAGE_TRIG",
        GunTrig = "GUN_TRIG",
        GunScreenTrig = "GUN_SCREEN_TRIG",
        CardestroyTrig = "CARDESTROY_TRIG",
        CarwaitTrig = "CARWAIT_TRIG",
        PedcarTrig = "PEDCAR_TRIG",
        CannonStart = "CANNON_START",
        DumPedBlockTrig = "DUM_PED_BLOCK_TRIG",
        ParkedPixels = "PARKED_PIXELS",
        ChopperEndpoint = "CHOPPER_ENDPOINT",
        MissionCounter = "MISSION_COUNTER",
        SecretMissionCounter = "SECRET_MISSION_COUNTER",
        MissionTotal = "MISSION_TOTAL",
        CarstuckTrig = "CARSTUCK_TRIG",
        BasicBarrier = "BASIC_BARRIER",
        AltDamageTrig = "ALT_DAMAGE_TRIG",
    }
}

/// How much of a command or declaration kind ppc-sim does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Every case of it the scripts use, as the original behaves.
    Done,
    /// Some of it: the uses ppc-sim cannot do yet wait on it, logged
    /// (`docs/MISSION_VM.md` says which).
    Part,
    /// Not yet: a process that reaches it waits on it, logged.
    Missing,
}

/// The commands the VM carries out. Any other one is logged with its section
/// and line and never takes its success path. `PARKED_ON`'s car does not
/// clear its place of the people and cars in the way first. `P_BRIEF`,
/// `P_BRIEF_TIMED`, `MESSAGE_BRIEF` and `CANCEL_BRIEFING` follow AmiGTA1
/// (<https://github.com/angree/AmiGTA1>, MIT; `native/gta_script_run.c`).
pub const IMPLEMENTED_OPS: &[Op] = &[
    Op::End,
    Op::MissionEnd,
    Op::Donowt,
    Op::Driveon,
    Op::Unused122,
    Op::Unused123,
    Op::Survive,
    Op::Startup,
    Op::Kickstart,
    Op::NextKick,
    Op::KeepThisProc,
    Op::KillProcess,
    Op::KillSideProc,
    Op::KillSpecProc,
    Op::SetKilltrig,
    Op::Disable,
    Op::Enable,
    Op::Compare,
    Op::ScoreCheck,
    Op::DropWantedLevel,
    Op::IncHeads,
    Op::AddALife,
    Op::IsPlayerOnTrain,
    Op::WreckATrain,
    Op::Inccount,
    Op::Deccount,
    Op::MobileBrief,
    Op::Brief,
    Op::SpeechBrief,
    Op::PBrief,
    Op::PBriefTimed,
    Op::MessageBrief,
    Op::CancelBriefing,
    Op::Answer,
    Op::OpenDoor,
    Op::CloseDoor,
    Op::DoorOn,
    Op::DoorOff,
    Op::Park,
    Op::Crane,
    Op::DoGta,
    Op::ParkedOn,
    Op::PixelCarOn,
    Op::ParkedPixelsOn,
    Op::BankAlarmOn,
    Op::BankAlarmOff,
    Op::BankRobbery,
    Op::LockDoor,
    Op::Dummyon,
    Op::DummyDriveOn,
    Op::Sendto,
    Op::CarOn,
    Op::ExplodeCar,
    Op::ExplPed,
    Op::Setbomb,
    Op::Armedmess,
    Op::Disarmmess,
    Op::ChangeBlock,
    Op::ChangeType,
    Op::Explode,
    Op::PlainExplBuilding,
    Op::ExplNoFire,
    Op::KillPed,
    Op::UnlockDoor,
    Op::SetNoCollide,
    Op::SetCollide,
    Op::Hunton,
    Op::Huntoff,
    Op::ModelHunt,
    Op::FreezeTimed,
    Op::FreezeEnter,
    Op::UnfreezeEnter,
    Op::Goto,
    Op::Locate,
    Op::Steal,
    Op::Mphone,
    Op::Reset,
    Op::ResetWithBriefs,
    Op::DeadArrested,
    Op::IsPedArrested,
    Op::IsPedStunned,
    Op::IsGoalDead,
    Op::Destroy,
    Op::IsPedInCar,
    Op::CheckCar,
    Op::GeneralOnscreen,
    Op::Arrow,
    Op::Arrowcar,
    Op::Arrowped,
    Op::RemapPed,
    Op::RemapCar,
    Op::ExplLast,
    Op::ChangePedType,
    Op::PedBack,
    Op::PedSendto,
    Op::WaitForPed,
    Op::SetPedSpeed,
    Op::PedWeapon,
    Op::PedPolice,
    Op::GetDriverInfo,
    Op::GetCarInfo,
    Op::PedOutOfCar,
    Op::ArrowOff,
    Op::PowerupOn,
    Op::PowerupOff,
    Op::IsPowerupDone,
    Op::KfProcess,
    Op::ResetKf,
    Op::FrenzySet,
    Op::FrenzyCheck,
    Op::StopFrenzy,
    Op::FrenzyBrief,
    Op::KfBriefTimed,
    Op::KfCancelBriefing,
    Op::KfBriefGeneral,
    Op::KfCancelGeneral,
    Op::StartModel,
    Op::DoModel,
    Op::ReturnControl,
    Op::KillCar,
    Op::FreeupCar,
    Op::PlayerAreBothOnscreen,
    Op::RedArrow,
    Op::RedArrowOff,
    Op::DropOn,
    Op::Makeobj,
    Op::GotoDropoff,
    Op::KillDrop,
    Op::KillObj,
    Op::Obtain,
    Op::Throw,
    Op::SetupRepo,
    Op::DoRepo,
    Op::HellOn,
    Op::PedOn,
];

/// Commands London's executables add to the original's 150, found only in
/// its scripts (`RED_ARROWCAR` in London 1969's `MISSUK.INI`; the two
/// drive-by commands in London 1961's `missuke.ini`). They are not in
/// [`Op`]'s table, whose order keeps the original's numbers, so the base
/// game's unknown-command rule is unchanged: [`Op::from_name`] still does not
/// know them. The VM looks a name up here when [`Op`] does not have it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LondonOp {
    RedArrowcar,
    PlayerDriveBy,
    PlayerDriveByOff,
}

impl LondonOp {
    pub const ALL: &[LondonOp] = &[
        LondonOp::RedArrowcar,
        LondonOp::PlayerDriveBy,
        LondonOp::PlayerDriveByOff,
    ];

    /// As the script writes it.
    pub const fn name(self) -> &'static str {
        match self {
            LondonOp::RedArrowcar => "RED_ARROWCAR",
            LondonOp::PlayerDriveBy => "PLAYER_DRIVE_BY",
            LondonOp::PlayerDriveByOff => "PLAYER_DRIVE_BY_OFF",
        }
    }

    pub fn from_name(word: &str) -> Option<LondonOp> {
        Self::ALL.iter().copied().find(|t| t.name() == word)
    }
}

/// Commands the VM carries out for only some of their uses.
pub const PARTIAL_OPS: &[Op] = &[];

/// The declarations ppc-sim reads. The world loads the start, crates and
/// shops with the level (`World::load_section`, `Pickups::from_section`);
/// when the mission runs, the crates are the script's `POWERUP_ON`s'. The
/// VM fires `TRIGGER`s, `MPHONES`, `PHONE_TOGG`s, `CARTRIGGER`s,
/// `DUM_MISSION_TRIG`s, `CORRECT_CAR_TRIG`s, `CARDESTROY_TRIG`s,
/// `DAMAGE_TRIG`s, `ALT_DAMAGE_TRIG`s, `GUN_TRIG`s, `GUN_SCREEN_TRIG`s,
/// `CARWAIT_TRIG`s, `CARSTUCK_TRIG`s, `MOVING_TRIG_HIRED`s, `MOVING_TRIG`s,
/// `CARBOMB_TRIG`s, `DUM_PED_BLOCK_TRIG`s and `PEDCAR_TRIG`s, counts with
/// the counters, points at `TARGET`s, rings the `TELEPHONE`s, makes the `PARKED`, `PARKED_PIXELS`, `HELLS` and
/// `FUTURECAR` cars, puts down the `OBJECT`s, `FUTURE` drop-offs and
/// `MAKEOBJ`'s `FUTURE` objects, makes
/// the `DOOR`s in the map and opens and shuts
/// them, edits the map at the `BLOCK_INFO`s and sets off
/// blasts at the `DUMMY`s. Every other
/// trigger-making kind gets its trigger record, in the original's order,
/// but none of them fires yet.
pub const READ_DECLS: &[DeclKind] = &[
    DeclKind::Player,
    DeclKind::Object,
    DeclKind::Crane,
    DeclKind::GtaDemand,
    DeclKind::Door,
    DeclKind::SpecificDoor,
    DeclKind::Barrier,
    DeclKind::BasicBarrier,
    DeclKind::ModelBarrier,
    DeclKind::SpecificBarr,
    DeclKind::Powerup,
    DeclKind::Spray,
    DeclKind::Bombshop,
    DeclKind::BombshopCost,
    DeclKind::Trigger,
    DeclKind::Mphones,
    DeclKind::PhoneTogg,
    DeclKind::Telephone,
    DeclKind::Counter,
    DeclKind::Target,
    DeclKind::Futurecar,
    DeclKind::Futureped,
    DeclKind::Ped,
    DeclKind::Parked,
    DeclKind::ParkedPixels,
    DeclKind::Cartrigger,
    DeclKind::DumMissionTrig,
    DeclKind::CorrectModTrig,
    DeclKind::CorrectCarTrig,
    DeclKind::CardestroyTrig,
    DeclKind::DamageTrig,
    DeclKind::AltDamageTrig,
    DeclKind::GunTrig,
    DeclKind::GunScreenTrig,
    DeclKind::CarwaitTrig,
    DeclKind::CarstuckTrig,
    DeclKind::MovingTrigHired,
    DeclKind::MovingTrig,
    DeclKind::CarbombTrig,
    DeclKind::DumPedBlockTrig,
    DeclKind::PedcarTrig,
    DeclKind::Hells,
    DeclKind::Future,
    // Kept by the original, but nothing in a single-player game acts on it
    // (DOSBox-X, docs/M6B_PROBES.md): there is nothing to do.
    DeclKind::TargetScore,
    // MIAMI's two (`20010 (4800,128,0) CHOPPER_ENDPOINT`, `(5632,16256,0)`)
    // are the only ones. No `START_CHOPPER` is in any script of the base
    // game or of London 1969 and 1961, so nothing starts a helicopter to
    // fly to the point (docs/M6B_PROBES.md, helicopter).
    DeclKind::ChopperEndpoint,
    DeclKind::MissionCounter,
    DeclKind::SecretMissionCounter,
    DeclKind::MissionTotal,
    DeclKind::BlockInfo,
    DeclKind::Dummy,
];

impl Op {
    pub fn status(self) -> Status {
        if IMPLEMENTED_OPS.contains(&self) {
            Status::Done
        } else if PARTIAL_OPS.contains(&self) {
            Status::Part
        } else {
            Status::Missing
        }
    }

    pub fn implemented(self) -> bool {
        self.status() == Status::Done
    }
}

impl DeclKind {
    pub fn read(self) -> bool {
        READ_DECLS.contains(&self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_keep_the_originals_numbers() {
        assert_eq!(Op::ALL.len(), 150);
        assert_eq!(DeclKind::ALL.len(), 72);
        for (n, op) in Op::ALL.iter().enumerate() {
            assert_eq!(usize::from(op.code()), n, "{op:?}");
        }
        for (n, k) in DeclKind::ALL.iter().enumerate() {
            assert_eq!(usize::from(k.code()), n, "{k:?}");
        }
        assert_eq!(Op::from_name("DONOWT").map(Op::code), Some(17));
        assert_eq!(Op::from_name("IS_PED_STUNNED").map(Op::code), Some(149));
        assert_eq!(
            DeclKind::from_name("TELEPHONE").map(DeclKind::code),
            Some(7)
        );
        assert_eq!(
            DeclKind::from_name("ALT_DAMAGE_TRIG").map(DeclKind::code),
            Some(71)
        );
    }

    #[test]
    fn lookup_is_whole_word_and_first_match() {
        assert_eq!(Op::from_name("XXXX"), Some(Op::Unused122));
        assert_eq!(Op::from_name("DONOWT "), None);
        assert_eq!(Op::from_name("donowt"), None);
        assert_eq!(Op::from_name("RED_ARROWCAR"), None, "London's, not GTA's");
        assert_eq!(
            LondonOp::from_name("RED_ARROWCAR"),
            Some(LondonOp::RedArrowcar)
        );
        assert_eq!(LondonOp::from_name("DONOWT"), None);
        assert_eq!(DeclKind::from_name("CAR"), Some(DeclKind::Car));
    }
}
