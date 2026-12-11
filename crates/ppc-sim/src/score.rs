//! The score, the multiplier, and the wanted level's heat.
//!
//! Ported from AmiGTA1 (<https://github.com/angree/AmiGTA1>, MIT;
//! `native/gta_score.c`), with streak and `GOURANGA!` behavior verified
//! against DOSBox-X gameplay and RAM-dump probes (`docs/M6B_PROBES.md`,
//! `docs/M6B_KRISHNA_TEST_PLAN.md`). In short:
//!
//! - **An award is a type and a reason.** The type is what was hit (a
//!   person, a car), the reason how (run over, shot, burnt, blown up); the
//!   reason picks a base. The same type again inside the streak window
//!   (13 game frames at 23.333 Hz) raises the streak, and the whole is
//!   multiplied by the player's multiplier.
//! - **A person pays the streak times the base; anything else doubles.**
//!   Every type except a plain passer-by pays the base doubled for each
//!   repeat, even with a base of 1 (verified via DOSBox-X scoring probes;
//!   AmiGTA1 treated a base of 1 as the bare count).
//! - **GOURANGA!** A Hare Krishna is type 7 ([`kind::KRISHNA`]), doubling
//!   like the rest: run over, 100, 200, 400 … The 7th in one streak adds
//!   12,300 times the multiplier (`ENGLISH.FXT` `8787` `GOURANGA!`), so a
//!   line of 7 run over pays 25,000 (verified in DOSBox-X play and probes,
//!   M6b).
//! - **A car he wrecked pays 100 when it blows up**, doubling for each more
//!   inside the window, as a chain of them goes up: 100, 200, 400 …
//!   (measured in `GTA8.EXE`, M6b). The far-off ones pay nothing; that is
//!   the weapons' to judge ([`crate::weapons`]).
//! - **Heat never cools.** A crime adds heat; only a respray, a bribe, a
//!   bust, a death or the script clear it. The wanted level is not kept:
//!   it is read off the heat against the city's thresholds each time the
//!   heat changes.
//! - **The crime counters** are this life's (the pager reads them on a
//!   bust) and the level's (the end screen's record).
//!
//! The multiplier starts at 1. The pickup, a mission reward and the bust
//! (which halves it) are M6's and M7's callers.

use crate::hash::StateHasher;

/// What was hit: the original's score types that the game reaches so far.
pub mod kind {
    /// A pedestrian.
    pub const CIVILIAN: u8 = 1;
    /// A Hare Krishna (leader, follower, or leaderless — AI types 21, 22, 42
    /// observed in `krishna_walk.probe` RAM dumps).
    pub const KRISHNA: u8 = 7;
    /// A car rammed.
    pub const RAM: u8 = 0x18;
    /// A car taken off its driver.
    pub const CAR: u8 = 0x1c;
    /// A car he wrecked, blowing up. Ours: the original's number for it is
    /// not known, only that a different award between two breaks the
    /// streak.
    pub const WRECK: u8 = 0x80;
    /// The score types of the script's own peds, by the original AI type
    /// that gives them (docs/M6B_PROBES.md §5). What the original calls
    /// them is not known. AI types 31-33, 39, 40, 50, 51 and 55:
    pub const TYPE_2: u8 = 2;
    /// AI type 23.
    pub const TYPE_8: u8 = 8;
    /// AI types 24 and 26-30.
    pub const TYPE_9: u8 = 9;
    /// AI types 41, 43-47 and 49, which §5's table reads as a flat 10,000:
    /// the player's killing them pays nothing (`ped_score.sh` measured 41,
    /// 43, 44, 45, 47 and 49; docs/M6B_PROBES.md, CHANGE_PED_TYPE
    /// numbering and score). Ours, as `WRECK` is.
    pub const UNPAID: u8 = 0x81;
    /// AI type 48 (`CHANGE_PED_TYPE 12`): doubles as types 2, 8 and 9 do,
    /// from 500 a time (`ped_score.sh`). Ours.
    pub const AI_48: u8 = 0x82;
}

/// How: the reason picks the base an award is multiplied from.
pub mod reason {
    pub const RUNOVER: u8 = 1;
    pub const BLOWN: u8 = 2;
    pub const SHOT: u8 = 5;
    pub const BURNED: u8 = 8;
}

/// The crimes, numbered as the original reports them.
pub mod crime {
    /// Ramming a car while driving at speed: 2 heat.
    pub const SHUNT: usize = 2;
    /// A pedestrian hit by his car: 50.
    pub const RUNOVER: usize = 3;
    /// A train taken: 10.
    pub const HIJACK: usize = 4;
    /// A car taken off its driver: 15.
    pub const CARJACK: usize = 5;
    /// 50; the original never reports it.
    pub const GTA: usize = 6;
    /// A round into a car, or a car destroyed: 1.
    pub const FIREARM: usize = 7;
    /// A pedestrian killed by a bullet, a fire or a blast: 100.
    pub const MURDER: usize = 8;
    pub const COUNT: usize = 10;
}

/// The heat stops here.
pub const HEAT_CAP: i32 = 2000;
/// The score stops here, as the original's does.
pub const SCORE_CAP: i64 = 999_999_999;
/// The streak window: the original's 13 game frames, counted on the
/// 23.333 Hz clock (557 ms). AmiGTA1 took them for 20 of our ticks (400 ms),
/// shorter than the 10 frames (429 ms) between the cars of a chain, whose
/// streak runs its whole length in `GTA8.EXE` (`tank_chain_view`, M6b).
pub const STREAK_FRAMES: i32 = 13;
/// What a wrecked car pays at the start of a streak.
pub const WRECK_VALUE: i64 = 100;
/// The Krishna in a streak that brings GOURANGA!, and what it adds before
/// the multiplier (verified via DOSBox-X scoring probes: 7-ped run-over
/// streak totals 25,000 = 12,700 + 12,300).
pub const GOURANGA_AT: i32 = 7;
pub const GOURANGA_BONUS: i64 = 12_300;
/// The highest wanted level.
pub const WANTED_MAX: i32 = 4;

/// The heat at which each level begins, for NYC, SANB and
/// MIAMI (the map's style number 1, 2, 3).
const THRESHOLDS: [[i32; 5]; 3] = [
    [0, 151, 251, 351, 501],
    [0, 101, 201, 251, 376],
    [0, 101, 176, 251, 351],
];

fn crime_heat(c: usize) -> i32 {
    match c {
        crime::SHUNT => 2,
        crime::RUNOVER | crime::GTA => 50,
        crime::HIJACK => 10,
        crime::CARJACK => 15,
        crime::FIREARM => 1,
        crime::MURDER | 9 => 100,
        _ => 0,
    }
}

fn kind_value(k: u8) -> i64 {
    // Every type the game reaches is worth 100 but the ram's 10, AI type
    // 48's 500 and the unpaid kills' nothing.
    match k {
        kind::RAM => 10,
        kind::AI_48 => 500,
        kind::UNPAID => 0,
        _ => 100,
    }
}

fn reason_base(r: u8) -> i64 {
    match r {
        2 => 3,
        3 | 7 | 8 => 10,
        4 => 7,
        5 | 6 => 2,
        _ => 1,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Score {
    pub score: i64,
    pub multiplier: i32,
    /// The last type scored, while the window is open.
    streak_kind: Option<u8>,
    streak_count: i32,
    streak_timer: i32,
    /// What the last award was worth.
    pub last_award: i64,
    /// Every award of types 1..=9: the kills a frenzy counts.
    pub kills: u32,
    /// GOURANGA! bonuses paid and not yet reported, multiplier included:
    /// the world takes them for its log ([`Score::take_gouranga`]).
    gouranga: i64,
    pub heat: i32,
    /// A crime he committed himself since the heat was last cleared. Owner, in the
    /// original: the police chase on heat alone, but only pull a driver out of
    /// his car once he has done something (a shunt did it; `INC_HEADS` did not).
    pub guilty: bool,
    /// The police shout this crime calls (VOCALCOM kind `0x13` a car taken, `0x14` a shot), for the
    /// world to give to the nearest cop; owner, in the original: "hold it" at once.
    pub shout: u8,
    /// 0..=4, read off the heat at every change.
    pub level: i32,
    /// The police cheat: the level reads 0 while the heat keeps rising.
    pub no_police: bool,
    /// This life's crimes, by [`crime`] number.
    pub crimes: [u32; crime::COUNT],
    /// The level's crimes.
    pub total: [u32; crime::COUNT],
    /// Which city's thresholds: 0 NYC, 1 SANB, 2 MIAMI.
    city: usize,
}

impl Score {
    /// A fresh score for a map of style number `style`.
    pub fn new(style: u8) -> Self {
        Score {
            score: 0,
            multiplier: 1,
            streak_kind: None,
            streak_count: 0,
            streak_timer: 0,
            last_award: 0,
            kills: 0,
            gouranga: 0,
            heat: 0,
            guilty: false,
            shout: 0,
            level: 0,
            no_police: false,
            crimes: [0; crime::COUNT],
            total: [0; crime::COUNT],
            city: match style {
                2 => 1,
                3 => 2,
                _ => 0,
            },
        }
    }

    /// The heat at which `level` begins in this city.
    pub fn threshold(&self, level: i32) -> i32 {
        THRESHOLDS[self.city][level.clamp(0, WANTED_MAX) as usize]
    }

    /// The level `heat` gives in this city.
    pub fn level_of(&self, heat: i32) -> i32 {
        (1..=WANTED_MAX)
            .take_while(|&l| heat >= self.threshold(l))
            .last()
            .unwrap_or(0)
    }

    /// One tick: on a game frame (`frame`, 23.333 Hz) the streak window
    /// closes a frame further.
    pub fn tick(&mut self, frame: bool) {
        if frame && self.streak_timer > 0 {
            self.streak_timer -= 1;
            if self.streak_timer == 0 {
                self.streak_kind = None;
                self.streak_count = 0;
            }
        }
    }

    /// A flat award, times the multiplier (shooting a car is 10).
    pub fn add(&mut self, value: i64) -> i64 {
        let award = i64::from(self.multiplier) * value;
        self.score = (self.score + award).min(SCORE_CAP);
        self.last_award = award;
        award
    }

    /// Score an event of `kind` for `reason`; returns what it was worth.
    pub fn event(&mut self, kind: u8, reason: u8) -> i64 {
        let base = reason_base(reason);
        if (1..=9).contains(&kind) {
            self.kills += 1;
        }
        self.streak(kind);
        // A person: the streak times the base. Anything else doubles for
        // each repeat (at most 19 times), a base of 1 too.
        let factor = if kind == kind::CIVILIAN {
            i64::from(self.streak_count) * base
        } else {
            base << (self.streak_count - 1).clamp(0, 19)
        };
        let award = self.add(factor * kind_value(kind));
        if kind == kind::KRISHNA && self.streak_count == GOURANGA_AT {
            let bonus = i64::from(self.multiplier) * GOURANGA_BONUS;
            self.score = (self.score + bonus).min(SCORE_CAP);
            self.gouranga += bonus;
        }
        award
    }

    /// The GOURANGA! bonuses paid since the last call, multiplier included.
    pub fn take_gouranga(&mut self) -> i64 {
        std::mem::take(&mut self.gouranga)
    }

    /// A car he wrecked blowing up: 100, doubling with each more inside the
    /// streak window (at most 19 times). Returns what it was worth.
    pub fn wreck(&mut self) -> i64 {
        self.streak(kind::WRECK);
        self.add(WRECK_VALUE << (self.streak_count - 1).clamp(0, 19))
    }

    /// The same type again inside the window counts up; anything else
    /// starts a new streak. The window opens again either way.
    fn streak(&mut self, kind: u8) {
        if self.streak_kind == Some(kind) && self.streak_timer > 0 {
            self.streak_count = (self.streak_count + 1).min(30);
        } else {
            self.streak_kind = Some(kind);
            self.streak_count = 1;
        }
        self.streak_timer = STREAK_FRAMES;
    }

    /// Report crime `c`: its heat, its counters, and the level read again.
    /// Returns a line when the level changed.
    pub fn crime(&mut self, c: usize) -> Option<String> {
        let before = self.level;
        self.guilty = true;
        match c {
            crime::CARJACK | crime::HIJACK | crime::GTA => self.shout = 0x13,
            crime::FIREARM => self.shout = 0x14,
            _ => {}
        }
        if c < crime::COUNT {
            self.crimes[c] += 1;
            self.total[c] += 1;
        }
        self.heat = (self.heat + crime_heat(c)).min(HEAT_CAP);
        self.relevel();
        (self.level != before).then(|| {
            format!(
                "score: wanted level {before} -> {} (heat {}, crime {c})",
                self.level, self.heat
            )
        })
    }

    /// Mission INC_HEADS sets the base heat, then reports crime 7.
    pub(crate) fn inc_heads(&mut self, count: i32) -> Option<String> {
        let (was_guilty, was_shout) = (self.guilty, self.shout);
        if self.level == WANTED_MAX {
            return None;
        }
        self.heat = if self.level == 3 {
            // GTA8.EXE starts from zero here, regardless of the operand.
            0
        } else {
            let target = match count {
                1..=3 => (self.level + count).min(WANTED_MAX),
                _ => WANTED_MAX,
            };
            self.threshold(target) + 1
        };
        let line = self.crime(crime::FIREARM);
        self.guilty = was_guilty;
        self.shout = was_shout;
        line
    }

    /// Raise the heat to exactly where `level` begins, when it is below
    /// (hitting a police car at level 0 makes it level 1). Never lowers.
    pub fn force_level(&mut self, level: i32) -> Option<String> {
        let before = self.level;
        self.heat = self.heat.max(self.threshold(level));
        self.relevel();
        (self.level != before).then(|| {
            format!(
                "score: wanted level {before} -> {} (forced, heat {})",
                self.level, self.heat
            )
        })
    }

    /// `BANK_ROBBERY`: 1,000 more heat, up to the cap, and four heads. From
    /// none it leaves 1,000 heat and level 4 (a DOSBox-X probe,
    /// docs/MISSION_VM.md); adding rather than setting is AmiGTA1's reading,
    /// and plays the same, as the heat never cools and 1,000 is past every
    /// city's level 4. The police cheat still hides the level.
    pub fn bank_robbery(&mut self) -> String {
        let before = self.level;
        self.heat = (self.heat + 1000).min(HEAT_CAP);
        self.heat = self.heat.max(self.threshold(WANTED_MAX));
        self.relevel();
        format!(
            "score: wanted level {before} -> {} (bank robbery, heat {})",
            self.level, self.heat
        )
    }

    /// Heat and level to nothing: a respray, a bribe, a bust, a death. The
    /// crime counters are kept for the pager.
    pub fn clear_heat(&mut self) -> Option<String> {
        let line = (self.level != 0 || self.heat != 0).then(|| {
            format!(
                "score: wanted level cleared (was {}, heat {})",
                self.level, self.heat
            )
        });
        self.heat = 0;
        self.guilty = false;
        self.level = 0;
        line
    }

    /// A new life: this life's counters start again.
    pub fn new_life(&mut self) {
        self.crimes = [0; crime::COUNT];
    }

    /// How many events of the current type have been scored in this streak.
    pub fn streak_count(&self) -> i32 {
        self.streak_count
    }

    fn relevel(&mut self) {
        self.level = if self.no_police {
            0
        } else {
            self.level_of(self.heat)
        };
    }

    pub fn sim_hash(&self, h: &mut StateHasher) {
        h.bytes(&self.score.to_le_bytes());
        h.i32(self.multiplier);
        h.i32(self.streak_kind.map_or(-1, i32::from));
        h.i32(self.streak_count);
        h.i32(self.streak_timer);
        h.u32(self.kills);
        h.bytes(&self.gouranga.to_le_bytes());
        h.i32(self.heat);
        h.i32(self.level);
        h.bool(self.no_police);
        for c in self.crimes.iter().chain(&self.total) {
            h.u32(*c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rocket_into_three_of_the_scripts_peds_pays_as_gta8_did() {
        // ped_score.sh: one blast, three kills of one type in one streak
        // (docs/M6B_PROBES.md, CHANGE_PED_TYPE numbering and score).
        let three = |k: u8, mult: i32| {
            let mut s = Score::new(1);
            s.multiplier = mult;
            for _ in 0..3 {
                s.event(k, reason::BLOWN);
            }
            s.score
        };
        assert_eq!(three(kind::CIVILIAN, 1), 1800, "AI 25, 35, 36, 53, 57");
        assert_eq!(three(kind::TYPE_9, 1), 2100, "AI 24, 26 to 30");
        assert_eq!(three(kind::AI_48, 1), 10_500, "1500, 3000, 6000");
        assert_eq!(three(kind::UNPAID, 1), 0, "AI 41, 43 to 45, 47, 49");
        // The multiplier counts as for every award (the owner's call: the
        // probe ran at x1).
        assert_eq!(three(kind::AI_48, 2), 21_000);
        assert_eq!(three(kind::UNPAID, 2), 0);
    }

    #[test]
    fn a_second_run_over_inside_the_window_is_worth_twice_the_first() {
        let mut s = Score::new(1);
        assert_eq!(s.event(kind::CIVILIAN, reason::RUNOVER), 100);
        assert_eq!(s.event(kind::CIVILIAN, reason::RUNOVER), 200);
        // Ticks between game frames leave the window open.
        for _ in 0..100 {
            s.tick(false);
        }
        assert_eq!(s.event(kind::CIVILIAN, reason::RUNOVER), 300);
        for _ in 0..STREAK_FRAMES {
            s.tick(true);
        }
        assert_eq!(s.event(kind::CIVILIAN, reason::SHOT), 200);
        assert_eq!(s.score, 800);
        assert_eq!(s.kills, 4);
    }

    #[test]
    fn wrecks_double_along_a_chain_and_anything_else_breaks_the_streak() {
        let mut s = Score::new(3);
        // A chain ten frames apart: inside the 13-frame window each time.
        let mut paid = Vec::new();
        for _ in 0..6 {
            paid.push(s.wreck());
            for _ in 0..10 {
                s.tick(true);
            }
        }
        assert_eq!(paid, [100, 200, 400, 800, 1600, 3200]);
        assert_eq!(s.score, 6300);
        assert_eq!(s.kills, 0);
        // A person in between starts again.
        s.wreck();
        s.event(kind::CIVILIAN, reason::BLOWN);
        assert_eq!(s.wreck(), 100);
        // So does the window running out.
        for _ in 0..STREAK_FRAMES {
            s.tick(true);
        }
        s.multiplier = 2;
        assert_eq!(s.wreck(), 200);
    }

    #[test]
    fn a_car_streak_doubles() {
        let mut s = Score::new(1);
        s.multiplier = 2;
        // The car's reason 0 has base 1, and doubles all the same.
        assert_eq!(s.event(kind::CAR, 0), 200);
        assert_eq!(s.event(kind::CAR, 0), 400);
        assert_eq!(s.event(kind::CAR, 0), 800);
        // A blown-up car (base 3) doubles each time.
        let mut s = Score::new(1);
        assert_eq!(s.event(kind::CAR, reason::BLOWN), 300);
        assert_eq!(s.event(kind::CAR, reason::BLOWN), 600);
        assert_eq!(s.event(kind::CAR, reason::BLOWN), 1200);
    }

    #[test]
    fn a_line_of_krishnas_run_over_pays_25000_with_gouranga() {
        let mut s = Score::new(1);
        let paid: Vec<i64> = (0..7)
            .map(|_| s.event(kind::KRISHNA, reason::RUNOVER))
            .collect();
        assert_eq!(paid, [100, 200, 400, 800, 1600, 3200, 6400]);
        assert_eq!(s.take_gouranga(), GOURANGA_BONUS);
        assert_eq!(s.take_gouranga(), 0);
        assert_eq!(s.score, 25_000);
        // Any weapon: shot, base 2, at x2.
        let mut s = Score::new(1);
        s.multiplier = 2;
        for _ in 0..7 {
            s.event(kind::KRISHNA, reason::SHOT);
        }
        assert_eq!(s.take_gouranga(), 2 * GOURANGA_BONUS);
        assert_eq!(s.score, 2 * (25_400 + GOURANGA_BONUS));
        // A rocket's and the flamethrower's too: the bonus counts the
        // Krishnas, not how they died (taken so with the owner, M6b; the
        // test plan's K6 totals).
        for (reason, total) in [(reason::BLOWN, 50_400), (reason::BURNED, 139_300)] {
            let mut s = Score::new(1);
            for _ in 0..7 {
                s.event(kind::KRISHNA, reason);
            }
            assert_eq!(s.take_gouranga(), GOURANGA_BONUS);
            assert_eq!(s.score, total);
        }
        // Broken by somebody else in between: no bonus.
        let mut s = Score::new(1);
        for k in 0..7 {
            if k == 3 {
                s.event(kind::CIVILIAN, reason::RUNOVER);
            }
            s.event(kind::KRISHNA, reason::RUNOVER);
        }
        assert_eq!(s.take_gouranga(), 0);
    }

    #[test]
    fn only_his_own_crime_makes_him_guilty_not_the_scripts_heat() {
        let mut s = Score::new(1);
        s.inc_heads(1);
        assert!(s.level > 0 && !s.guilty, "heads alone: chased, not guilty");
        s.crime(crime::SHUNT);
        assert!(s.guilty);
        s.clear_heat();
        assert!(!s.guilty);
    }

    #[test]
    fn a_theft_or_a_shot_calls_hold_it_but_the_scripts_heat_does_not() {
        let mut s = Score::new(1);
        s.inc_heads(1);
        assert_eq!(s.shout, 0, "script heat is silent");
        s.crime(crime::SHUNT);
        assert_eq!(s.shout, 0, "a shunt is not called");
        s.crime(crime::CARJACK);
        assert_eq!(s.shout, 0x13);
        s.crime(crime::FIREARM);
        assert_eq!(s.shout, 0x14);
    }

    #[test]
    fn the_level_reads_the_cities_thresholds() {
        let mut s = Score::new(1);
        for _ in 0..3 {
            assert_eq!(s.crime(crime::RUNOVER), None);
        }
        assert!(s.crime(crime::RUNOVER).is_some());
        assert_eq!((s.heat, s.level), (200, 1));
        assert_eq!(Score::new(2).level_of(200), 1);
        assert_eq!(Score::new(2).level_of(201), 2);
        assert_eq!(Score::new(3).level_of(351), 4);
        assert_eq!(s.level_of(HEAT_CAP), 4);
    }

    #[test]
    fn forcing_a_level_never_lowers_and_clearing_keeps_the_counts() {
        let mut s = Score::new(1);
        s.force_level(1);
        assert_eq!((s.heat, s.level), (151, 1));
        s.crime(crime::MURDER);
        s.force_level(1);
        assert_eq!((s.heat, s.level), (251, 2));
        s.clear_heat();
        assert_eq!((s.heat, s.level), (0, 0));
        assert_eq!(s.crimes[crime::MURDER], 1);
        s.new_life();
        assert_eq!(s.crimes[crime::MURDER], 0);
        assert_eq!(s.total[crime::MURDER], 1);
    }

    #[test]
    fn inc_heads_sets_city_heat_and_records_one_firearm_crime_below_four_heads() {
        for (style, heat) in [
            (1, [153, 253, 353, 503]),
            (2, [103, 203, 253, 378]),
            (3, [103, 178, 253, 353]),
        ] {
            for (start, count, expected_level) in [
                (0, 0, 4),
                (0, 1, 1),
                (0, 2, 2),
                (0, 3, 3),
                (0, 4, 4),
                (1, 1, 2),
                (1, 2, 3),
                (1, i32::MAX, 4),
                (2, 1, 3),
                (2, 3, 4),
                (2, -1, 4),
                (3, 0, 0),
                (3, 1, 0),
                (3, 4, 0),
                (4, 1, 4),
            ] {
                let mut s = Score::new(style);
                s.force_level(start);
                if start == 4 {
                    s.heat = 1000; // Four heads from BANK_ROBBERY.
                }
                s.inc_heads(count);
                let expected_heat = match (start, expected_level) {
                    (4, _) => 1000,
                    (_, 0) => 1,
                    (_, level) => heat[(level - 1) as usize],
                };
                assert_eq!((s.level, s.heat), (expected_level, expected_heat));
                let mut crimes = [0; crime::COUNT];
                crimes[crime::FIREARM] = u32::from(start < 4);
                assert_eq!(s.crimes, crimes);
                assert_eq!(s.total, crimes);
            }
        }
    }

    #[test]
    fn heat_is_capped_and_the_police_cheat_hides_the_level() {
        let mut s = Score::new(1);
        s.no_police = true;
        for _ in 0..30 {
            s.crime(crime::MURDER);
        }
        assert_eq!((s.heat, s.level), (HEAT_CAP, 0));
    }

    #[test]
    fn a_bank_robbery_adds_a_thousand_heat_and_four_heads() {
        for style in 1..=3 {
            let mut s = Score::new(style);
            s.bank_robbery();
            assert_eq!((s.heat, s.level), (1000, 4));
            // An INC_HEADS at four heads keeps all of it (DOSBox-X).
            s.inc_heads(1);
            assert_eq!((s.heat, s.level), (1000, 4));
            s.bank_robbery();
            assert_eq!((s.heat, s.level), (2000, 4));
            s.bank_robbery();
            assert_eq!((s.heat, s.level), (HEAT_CAP, 4));
        }
        let mut s = Score::new(1);
        s.inc_heads(1);
        let line = s.bank_robbery();
        assert_eq!((s.heat, s.level), (1153, 4));
        assert_eq!(line, "score: wanted level 1 -> 4 (bank robbery, heat 1153)");
        let mut s = Score::new(1);
        s.no_police = true;
        s.bank_robbery();
        assert_eq!((s.heat, s.level), (1000, 0));
    }
}
