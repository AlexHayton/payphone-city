//! Bridges `ppc-sim`'s pure state and one-shot events to `ppc-audio`.

use ppc_assets::AssetSource;
use ppc_audio::Audio;
use ppc_audio::sfx::{engine_rate, positional};
use ppc_formats::cmp::Face;
use ppc_sim::audio::{AudioEvent, snd};
use ppc_sim::cars::Siren;
use ppc_sim::map::SimMap;
use ppc_sim::ppc_fixed::trig::{cos, sin};
use ppc_sim::world::{Doing, World};

/// Ten 50-frame AI horn patterns from `GTA8.EXE` (`0x1302b1`, AmiGTA1
/// `gta_main.c:10042`). Indexed by `[honk_pat - 1][49 - honk]`.
const HONK_ROWS: [&[u8; 50]; 10] = [
    b"########################################..........",
    b"##########....####....####....##########..........",
    b"##########.............#################..........",
    b"############...#####....################..........",
    b"######.....###################...#######..........",
    b"########################.....###########..........",
    b"#######....######....####...############..........",
    b"######....#############...........................",
    b"######...###..#######.............................",
    b"#############...###..########..###................",
];

/// Per-level transient state for continuous audio loops and voice cooldowns
/// (not sim state).
#[derive(Default)]
pub struct SoundState {
    was_driving: bool,
    bus_top_speed: i32,
    voice_lcg: u32,
    crash_dice: u32,
    shout_last: Option<u8>,
    shout_cool: [i32; 3],
    yell_cool: i32,
    scream_turn: u8,
    scream_cool: i32,
}

impl SoundState {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Original GTA voice LCG: `(x * 0x79 + 1) % 0x800`.
    fn voice_rand(&mut self) -> u32 {
        self.voice_lcg = (self.voice_lcg.wrapping_mul(0x79).wrapping_add(1)) % 0x800;
        self.voice_lcg
    }

    fn crash_roll_over_half(&mut self) -> bool {
        if self.crash_dice == 0 {
            self.crash_dice = 1;
        }
        self.crash_dice = self
            .crash_dice
            .wrapping_mul(1_103_515_245)
            .wrapping_add(12_345);
        ((self.crash_dice >> 16) % 100) > 50
    }
}

/// Drive in-game SFX, voices, continuous vehicle/siren/wreck loops, and radio
/// for the current frame.
pub fn tick(
    audio: &mut Audio,
    state: &mut SoundState,
    world: &mut World,
    src: Option<&dyn AssetSource>,
    dt_secs: f64,
    paused: bool,
    radio_next: bool,
) -> crate::gamepad::Rumble {
    let [lx, ly, _] = world.player_pos();
    let mut rumble = crate::gamepad::Rumble::default();

    // 1. Drain one-shot SFX and VOCALCOM speech emitted by the simulation.
    for ev in world.drain_audio() {
        match ev {
            AudioEvent::Sfx { id, x, y, layer } => {
                let cov = covered(&world.map, x, y, layer);
                if let Some((gain, pan)) = positional(x, y, lx, ly, cov) {
                    audio.play_level_sfx(id, gain, pan, None);
                    if !paused {
                        rumble = rumble.merge(sfx_rumble(id, gain));
                    }
                }
            }
            AudioEvent::Voice { line, pos, cut } => match pos {
                None => audio.speak(line, 1.0, 0.0, cut),
                Some((x, y, layer)) => {
                    let cov = covered(&world.map, x, y, layer);
                    if let Some((gain, pan)) = positional(x, y, lx, ly, cov) {
                        audio.speak(line, gain, pan, cut);
                    }
                }
            },
            AudioEvent::FootShout { x, y, layer } => {
                let id = snd::FOOT_SHOUT_BASE + (state.voice_rand() & 1) as u8;
                let cov = covered(&world.map, x, y, layer);
                if let Some((gain, pan)) = positional(x, y, lx, ly, cov) {
                    audio.play_level_sfx(id, gain, pan, None);
                }
            }
            AudioEvent::CopShout {
                kind,
                ped,
                x,
                y,
                layer,
            } => {
                if audio.is_speaking() || state.shout_last == Some(kind) {
                    continue;
                }
                let k = kind.wrapping_sub(0x12) as usize;
                if kind != 0x15 {
                    if k > 2 {
                        continue;
                    }
                    let c = state.shout_cool[k];
                    state.shout_cool[k] = c - 1;
                    if c > 0 {
                        continue;
                    }
                }
                let cov = covered(&world.map, x, y, layer);
                if let Some((gain, pan)) = positional(x, y, lx, ly, cov) {
                    let line = kind.saturating_add((ped % 3) * 4);
                    audio.speak(line, gain, pan, false);
                    state.shout_last = Some(kind);
                    if kind != 0x15 {
                        state.shout_cool[k] = 50;
                    }
                }
            }
            AudioEvent::StreetYell {
                x,
                y,
                layer,
                chance_half,
            } => {
                if chance_half && !state.crash_roll_over_half() {
                    continue;
                }
                let r = state.voice_rand();
                if audio.is_speaking() {
                    continue;
                }
                let c = state.yell_cool;
                state.yell_cool = c - 1;
                if c >= 0 {
                    continue;
                }
                let cov = covered(&world.map, x, y, layer);
                if let Some((gain, pan)) = positional(x, y, lx, ly, cov) {
                    audio.speak(30 + (r % 21) as u8, gain, pan, false);
                    state.yell_cool = (r % 6 + 4) as i32;
                }
            }
            AudioEvent::Panic { x, y, layer, first } => {
                let r = state.voice_rand();
                let cov = covered(&world.map, x, y, layer);
                let pos = positional(x, y, lx, ly, cov);
                if first && let Some((gain, pan)) = pos {
                    audio.play_level_sfx(snd::SCREAM_HIGH - state.scream_turn, gain, pan, None);
                }
                state.scream_turn = (state.scream_turn + 1) % 3;
                if !audio.is_speaking() {
                    let c = state.scream_cool;
                    state.scream_cool = c - 1;
                    if c < 0
                        && let Some((gain, pan)) = pos
                    {
                        audio.speak(62 + (r % 8) as u8, gain, pan, false);
                        state.scream_cool = 3;
                    }
                }
            }
            AudioEvent::FrenzyCheer => {
                let r = state.voice_rand();
                let line = 7 + (r & 3) as u8;
                let gain = (60 + (r % 40)) as f32 / 127.0;
                audio.speak(line, gain, 0.0, false);
            }
        }
    }

    if paused {
        audio.stop_loops();
        return rumble;
    }

    // 2. Continuous vehicle loops: engine note, tyre skid, bus air brake, horn.
    let driving = world.doing == Doing::Driving;
    if driving && let Some(d) = &world.driven {
        let ci = &world.cars[d.veh.model];
        let v = signed_speed(d.veh.vx, d.veh.vy, d.veh.angle());
        let abs_v = v.abs();
        let engine_sample = snd::ENGINE_BASE.saturating_add(ci.engine);
        let (hz, gain) = engine_rate(ci.sound_function, engine_sample, v, d.air.is_some());
        audio.set_engine(Some(engine_sample), hz, gain);

        // Tyre skid.
        let bus = ci.sound_function == 5;
        let mut x = if d.veh.skid_level > 0 {
            20 * d.veh.skid / d.veh.skid_level
        } else {
            0
        };
        if d.veh.sliding && abs_v > 2 && x < 14 {
            x = 21;
        }
        if bus {
            x /= 2;
        }
        let skidding = d.air.is_none() && ((bus && abs_v > 14 && x > 20) || (!bus && x > 12));
        if skidding {
            let shz = 8000.0 + 150.0 * (x as f64);
            audio.set_skid(Some(snd::SKID), shz, (gain * 0.85).clamp(0.15, 0.7));
        } else {
            audio.set_skid(None, 8000.0, 0.0);
        }

        // Bus air brake on coming to a stop from above speed 4.
        if bus {
            if abs_v > state.bus_top_speed {
                state.bus_top_speed = abs_v;
            }
            if abs_v == 0 && state.bus_top_speed > 4 {
                audio.play_level_sfx(snd::AIR_BRAKE, 0.75, 0.0, None);
                state.bus_top_speed = 0;
            }
        } else {
            state.bus_top_speed = 0;
        }

        // Player horn (models with horn < 60; >= 60 use the siren).
        if d.horn && ci.horn < 60 {
            let n = snd::HORN_BASE + ci.horn / 10;
            let base = f64::from(audio.level_sample_rate(n).unwrap_or(11025));
            let hz = base + f64::from(ci.horn % 10) * 512.0;
            audio.set_horn(Some(n), hz, 0.85, 0.0);
        } else {
            drive_ai_horn(audio, world, lx, ly);
        }
    } else {
        state.bus_top_speed = 0;
        audio.set_engine(None, 18000.0, 0.0);
        audio.set_skid(None, 8000.0, 0.0);
        drive_ai_horn(audio, world, lx, ly);
    }

    // 3. Siren: player's own emergency vehicle takes priority, else nearest chasing cop.
    if driving
        && let Some(d) = &world.driven
        && d.siren != Siren::Off
    {
        let sample = if d.siren == Siren::Sounding {
            snd::SIREN_YELP
        } else {
            snd::SIREN
        };
        audio.set_siren(Some(sample), 0.85, 0.0);
    } else {
        let mut best: Option<(u8, f32, f32)> = None;
        for c in world.traffic.live() {
            if c.cop < 2 || c.wrecked {
                continue;
            }
            let cov = covered(&world.map, c.x as i32, c.y as i32, c.layer);
            if let Some((gain, pan)) = positional(c.x as i32, c.y as i32, lx, ly, cov)
                && best.is_none_or(|b| gain > b.1)
            {
                let sample = if c.lead_kind != 0 {
                    snd::SIREN_YELP
                } else {
                    snd::SIREN
                };
                best = Some((sample, gain * 0.85, pan));
            }
        }
        match best {
            Some((sample, gain, pan)) => audio.set_siren(Some(sample), gain, pan),
            None => audio.set_siren(None, 0.0, 0.0),
        }
    }

    // 4. Nearest burning wreck crackle.
    let mut best_wreck: Option<(f32, f32)> = None;
    for c in world.traffic.live() {
        if !(c.wrecked || c.fuse > 0 || c.fire_ticks > 0) {
            continue;
        }
        let cov = covered(&world.map, c.x as i32, c.y as i32, c.layer);
        if let Some((gain, pan)) = positional(c.x as i32, c.y as i32, lx, ly, cov)
            && best_wreck.is_none_or(|b| gain > b.0)
        {
            best_wreck = Some((gain * 0.7, pan));
        }
    }
    match best_wreck {
        Some((gain, pan)) => audio.set_wreck_fire(Some(snd::WRECK_FIRE), gain, pan),
        None => audio.set_wreck_fire(None, 0.0, 0.0),
    }

    // 4b. Nearest passing convertible with a blaring radio ("street noise").
    match nearest_car_radio(world, lx, ly, |id| audio.level_sample_audible(id)) {
        Some((sample, gain, pan)) => audio.set_car_radio(Some(sample), gain, pan),
        None => audio.set_car_radio(None, 0.0, 0.0),
    }

    // Bank bells carry 32 blocks. Positions in the mission VM use 64 pixels
    // per block, while the listener uses 32 pixels per block in 16.16.
    let listener = [lx >> 15, ly >> 15];
    let bell = world
        .mission
        .iter()
        .flat_map(|vm| vm.bank_alarms.iter().flatten())
        .map(|&[x, y, _]| {
            let dx = i64::from(x) - i64::from(listener[0]);
            let dy = i64::from(y) - i64::from(listener[1]);
            (dx.abs() + dy.abs(), dx)
        })
        .min_by_key(|&(distance, _)| distance);
    if let Some((distance, dx)) = bell.filter(|&(distance, _)| distance < 2048) {
        audio.set_bank_alarm(
            Some(snd::BANK_ALARM),
            1.0 - distance as f32 / 2048.0,
            (dx as f32 / 512.0).clamp(-0.85, 0.85),
        );
    } else {
        audio.set_bank_alarm(None, 0.0, 0.0);
    }

    // 5. Clock-based CD-audio radio.
    audio.radio.advance(dt_secs);
    if let Some(src) = src {
        if driving && !state.was_driving {
            if let Some(d) = &world.driven {
                let ci = &world.cars[d.veh.model];
                let is_police = ppc_sim::cars::has_siren(ci.model);
                if let Some((path, start)) = audio
                    .radio
                    .station_for_car(ci.radio, is_police)
                    .map(|(s, t)| (s.path.clone(), t))
                {
                    audio.play_radio_file(src, &path, start);
                }
            }
        } else if !driving && state.was_driving && audio.radio.music_mode == 0 {
            audio.radio.stop();
            audio.stop_music();
        } else if audio.radio.music_mode == 1
            && let Some((path, start)) = audio
                .radio
                .ensure_constant()
                .map(|(s, t)| (s.path.clone(), t))
        {
            audio.play_radio_file(src, &path, start);
        }

        if radio_next
            && (driving || audio.radio.music_mode == 1)
            && let Some((path, start)) =
                audio.radio.next_station().map(|(s, t)| (s.path.clone(), t))
        {
            audio.play_radio_file(src, &path, start);
        }
    }
    state.was_driving = driving;
    rumble
}

fn sfx_rumble(id: u8, gain: f32) -> crate::gamepad::Rumble {
    let g = gain.clamp(0.0, 1.0);
    let (strong, weak, duration_ms) = match id {
        snd::EXPLOSION => (0.85, 0.65, 260),
        snd::ROCKET => (0.55, 0.35, 140),
        snd::PISTOL => (0.25, 0.45, 70),
        snd::MACHINEGUN => (0.18, 0.35, 55),
        snd::FLAME => (0.12, 0.22, 65),
        snd::CRASH | snd::IMPACT_HARD => (0.65, 0.40, 160),
        snd::IMPACT_MED | snd::WALL => (0.38, 0.25, 110),
        snd::IMPACT_LIGHT | snd::PUNCH | snd::BULLET_HIT => (0.15, 0.25, 60),
        _ => return crate::gamepad::Rumble::default(),
    };
    crate::gamepad::Rumble {
        strong: strong * g,
        weak: weak * g,
        duration_ms,
    }
}

/// Drive GTA8.EXE's mission-brief chatter (`0xe4d20`) for spoken briefs
/// (`Phone`, `Talk`, or `Mobile`).
pub fn tick_brief(
    audio: &mut Audio,
    state: &mut SoundState,
    chatter_len: Option<usize>,
    active: bool,
    paused: bool,
) {
    if paused || !active {
        audio.stop_brief();
        return;
    }
    if let Some(len) = chatter_len {
        let r1 = state.voice_rand() as usize;
        let r2 = state.voice_rand() as usize;
        audio.play_brief_chatter(len, r1, r2);
    }
}

/// Drive the horn loop from the nearest honking AI car within 16 blocks whose
/// 50-frame pattern (`HONK_ROWS`) is currently active.
fn drive_ai_horn(audio: &mut Audio, world: &World, lx: i32, ly: i32) {
    struct AiHorn {
        sample: u8,
        hz: f64,
        gain: f32,
        pan: f32,
    }
    // Track nearest honking car by raw proximity gain so a gap in the closest
    // car's pattern isn't overridden by a farther car.
    let mut best_dist: f32 = 0.0;
    let mut best: Option<AiHorn> = None;
    for c in world.traffic.live() {
        if c.honk == 0 || c.honk > 40 || c.honk_pat == 0 || c.honk_pat > 10 {
            continue;
        }
        let Some(ci) = world.cars.get(c.model) else {
            continue;
        };
        if ci.horn >= 60 {
            continue;
        }
        let cov = covered(&world.map, c.x as i32, c.y as i32, c.layer);
        if let Some((gain, pan)) = positional(c.x as i32, c.y as i32, lx, ly, cov)
            && gain > best_dist
        {
            best_dist = gain;
            let on = HONK_ROWS[usize::from(c.honk_pat - 1)][usize::from(49 - c.honk)] == b'#';
            best = if on {
                let sample = snd::HORN_BASE + ci.horn / 10;
                let base = f64::from(audio.level_sample_rate(sample).unwrap_or(11025));
                let hz = base + f64::from(ci.horn % 10) * 512.0;
                Some(AiHorn {
                    sample,
                    hz,
                    gain: gain * 0.85,
                    pan,
                })
            } else {
                None
            };
        }
    }
    match best {
        Some(h) => audio.set_horn(Some(h.sample), h.hz, h.gain, h.pan),
        None => audio.set_horn(None, 11025.0, 0.0, 0.0),
    }
}

/// Pick the loudest audible passing convertible radio within 16 blocks:
/// `(sample, gain, pan)`.
fn nearest_car_radio(
    world: &World,
    lx: i32,
    ly: i32,
    audible: impl Fn(u8) -> bool,
) -> Option<(u8, f32, f32)> {
    let mut best: Option<(u8, f32, f32)> = None;
    for c in world.traffic.live() {
        if c.wrecked || (c.abandoned && !c.driver) {
            continue;
        }
        let Some(ci) = world.cars.get(c.model) else {
            continue;
        };
        if ci.convertible & 1 == 0 {
            continue;
        }
        let Some(sample) = snd::for_car_radio(ci.radio).filter(|&id| audible(id)) else {
            continue;
        };
        let cov = covered(&world.map, c.x as i32, c.y as i32, c.layer);
        if let Some((gain, pan)) = positional(c.x as i32, c.y as i32, lx, ly, cov) {
            let scaled = gain * 0.8;
            if best.is_none_or(|b| scaled > b.1) {
                best = Some((sample, scaled, pan));
            }
        }
    }
    best
}

/// Signed speed in original units (half a sim pixel per physics step), positive
/// when moving along the nose and negative in reverse.
fn signed_speed(vx: i64, vy: i64, angle: i32) -> i32 {
    let ax = vx.abs();
    let ay = vy.abs();
    let mag = if ax > ay { ax + ay / 2 } else { ay + ax / 2 };
    let v = (mag / 32768) as i32;
    let fx = i64::from(sin(angle));
    let fy = -i64::from(cos(angle));
    if (vx >> 8) * fx + (vy >> 8) * fy < 0 {
        -v
    } else {
        v
    }
}

/// Roof/bridge/tunnel cover test (AmiGTA1 `covered()`): true when the block at
/// `layer` has a non-flat, non-slope lid or any block above has a non-flat lid.
fn covered(map: &SimMap, x: i32, y: i32, layer: i32) -> bool {
    let bx = (x >> 21).clamp(0, 255) as usize;
    let by = (y >> 21).clamp(0, 255) as usize;
    let cmp = map.cmp();
    let z0 = layer.clamp(0, 5) as usize;
    if let Some(b) = cmp.block(bx, by, z0)
        && b.face(Face::Lid) != 0
        && (b.type_map & 0x3f80) == 0
    {
        return true;
    }
    for z in (z0 + 1)..6 {
        if let Some(b) = cmp.block(bx, by, z)
            && b.face(Face::Lid) != 0
            && (b.type_map & 0x0080) == 0
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use ppc_formats::cmp::{Block, Cmp, CmpBuilder};
    use ppc_formats::style::{CarDoor, CarInfo};

    #[test]
    fn heavier_sounds_rumble_harder_and_quiet_ones_less() {
        let strength = |r: crate::gamepad::Rumble| r.strong.max(r.weak);
        let blast = sfx_rumble(snd::EXPLOSION, 1.0);
        let crash = sfx_rumble(snd::CRASH, 1.0);
        let pistol = sfx_rumble(snd::PISTOL, 1.0);
        let gun = sfx_rumble(snd::MACHINEGUN, 1.0);
        assert!(strength(blast) > strength(crash));
        assert!(strength(crash) > strength(pistol));
        assert!(strength(pistol) > strength(gun));
        assert!(blast.duration_ms > gun.duration_ms);
        // Distance (gain) scales the strength, not the length.
        let far = sfx_rumble(snd::EXPLOSION, 0.25);
        assert!((far.strong - blast.strong * 0.25).abs() < 1e-6);
        assert_eq!(far.duration_ms, blast.duration_ms);
        // Gain outside 0..=1 is clamped.
        assert!((sfx_rumble(snd::EXPLOSION, 3.0).strong - blast.strong).abs() < 1e-6);
        assert!(!sfx_rumble(snd::EXPLOSION, -1.0).is_nonzero());
    }

    #[test]
    fn sounds_without_a_jolt_do_not_rumble() {
        for id in [snd::FOOT_SHOUT_BASE, snd::SCREAM_HIGH, snd::ENGINE_BASE] {
            assert!(!sfx_rumble(id, 1.0).is_nonzero(), "sound {id:#x}");
        }
    }

    fn test_car(convertible: u8, radio: u8) -> CarInfo {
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
            convertible,
            engine: 0,
            radio,
            horn: 0,
            sound_function: 0,
            fast_change: 0,
            doors: vec![CarDoor {
                rpy: 0,
                rpx: 0,
                object: 0,
                delta: 0,
            }],
        }
    }

    fn flat_world(cars: Vec<CarInfo>) -> World {
        use ppc_sim::map::WallTiles;
        use ppc_sim::view::SimView;
        use ppc_sim::world::Start;

        let mut b = CmpBuilder::new(1);
        let floor = Block {
            faces: [0, 0, 0, 0, 1],
            ..Block::default()
        };
        let road = Block {
            type_map: 0x0081,
            ..Block::default()
        };
        for x in 0..40u8 {
            for y in 0..40u8 {
                b.set(x, y, 1, floor).set(x, y, 2, road);
            }
        }
        let cmp = Cmp::parse(&b.build()).unwrap();
        let map = SimMap::new(cmp, WallTiles::gta(1));
        World::new(
            map,
            cars,
            SimView::GAME,
            Start {
                bx: 20,
                by: 20,
                angle: None,
            },
        )
    }

    #[test]
    fn passing_convertible_radio_picks_loudest_audible_driven_car() {
        let cars = vec![
            test_car(0, 0), // 0: closed-roof
            test_car(1, 0), // 1: convertible, radio 0 -> 0x7e
            test_car(1, 3), // 2: convertible, radio 3 -> 0x80
            test_car(1, 2), // 3: convertible, radio 2 -> None
        ];
        let mut w = flat_world(cars);
        let [lx, ly, _] = w.player_pos();

        // Closed-roof car right next to the player is silent.
        let s_closed = w
            .traffic
            .abandon(
                &w.cars,
                0,
                i64::from(lx) + (16 << 16),
                i64::from(ly),
                0,
                2,
                -1,
                0,
            )
            .unwrap();
        w.traffic.wake(s_closed);
        assert_eq!(nearest_car_radio(&w, lx, ly, |_| true), None);

        // Abandoned (parked, no driver) convertible is silent.
        let s_parked = w
            .traffic
            .abandon(
                &w.cars,
                1,
                i64::from(lx) + (32 << 16),
                i64::from(ly),
                0,
                2,
                -1,
                0,
            )
            .unwrap();
        assert_eq!(nearest_car_radio(&w, lx, ly, |_| true), None);

        // Once driven, it plays 0x7e panned right.
        w.traffic.wake(s_parked);
        let (sample, gain, pan) = nearest_car_radio(&w, lx, ly, |_| true).unwrap();
        assert_eq!(sample, snd::RADIO_BASE);
        assert!(gain > 0.7 && gain < 0.8, "unexpected gain {gain}");
        assert!(pan > 0.0);

        // Closer convertible with radio 2 (no snippet) does not override it.
        let s_none = w
            .traffic
            .abandon(
                &w.cars,
                3,
                i64::from(lx) - (16 << 16),
                i64::from(ly),
                0,
                2,
                -1,
                0,
            )
            .unwrap();
        w.traffic.wake(s_none);
        assert_eq!(
            nearest_car_radio(&w, lx, ly, |_| true).unwrap().0,
            snd::RADIO_BASE
        );

        // Closer convertible with radio 3 (0x80) wins when audible, but is skipped
        // when 0x80 is a silent placeholder in the city's bank.
        let s_close = w
            .traffic
            .abandon(
                &w.cars,
                2,
                i64::from(lx) - (20 << 16),
                i64::from(ly),
                0,
                2,
                -1,
                0,
            )
            .unwrap();
        w.traffic.wake(s_close);
        let (s_all, _, pan_all) = nearest_car_radio(&w, lx, ly, |_| true).unwrap();
        assert_eq!(s_all, snd::RADIO_BASE + 2);
        assert!(pan_all < 0.0);
        let (s_filtered, _, pan_filtered) =
            nearest_car_radio(&w, lx, ly, |id| id != snd::RADIO_BASE + 2).unwrap();
        assert_eq!(s_filtered, snd::RADIO_BASE);
        assert!(pan_filtered > 0.0);
    }
}
