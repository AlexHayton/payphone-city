//! State-only police pursuit regression. See sanb_idle below.
use super::{Car, Claim};
use crate::{
    input::{Buttons, TickInput},
    map::{SimMap, WallTiles},
    mission::vm::{Proc, SLOTS},
    peds::Peds,
    player::Player,
    score::Score,
    service::Service,
    view::{SimCamera, SimView},
    world::{Start, World},
};
use bincode::Options;
use ppc_assets::{
    DataPath, Dataset,
    level::{self, Level},
};

fn city() -> World {
    let src = DataPath::resolve(None).unwrap().open().unwrap();
    let files = level::find(src.as_ref(), Dataset::Gta, 102).unwrap();
    let level = Level::load(src.as_ref(), files).unwrap();
    let walls = WallTiles::for_map(level.map.style_number, true);
    let section = &level.files.mission;
    let mut w = World::new(
        SimMap::new(level.map, walls),
        level.style.cars,
        SimView::GAME,
        Start::from_section(section).unwrap(),
    );
    w.load_section(section);
    w.start_mission();
    w
}

#[derive(serde::Deserialize)]
enum Vehicle {
    // Reuse parked vehicles and idle patrols from the installed level.
    Local(u64),
    Dynamic(Box<Car>),
}

#[derive(serde::Deserialize)]
// Deliberately omit the map, navigation caches, mission program, HUD and text.
// Only the running process slots are needed from the mission VM. A background
// process spawns a car after 1,022 ticks, affecting subsequent dispatch.
struct Pursuit {
    processes: [Proc; SLOTS],
    tick: u32,
    view: SimView,
    camera: SimCamera,
    player: Player,
    score: Score,
    peds: Peds,
    service: Service,
    cars: Vec<Vehicle>,
    claims: Vec<Claim>,
    seed: u64,
    spawn_wait: i32,
    traffic_tick: u64,
    route_turn: usize,
    next_serial: u64,
    pl_still: i32,
    cop_countdown: i32,
    cop_spawn_cool: i32,
    rb_zone: i32,
    rb_timer: i32,
    rb_check: i32,
    honk_rng: u64,
}

impl Pursuit {
    fn apply(self, w: &mut World) {
        let vm = w.mission.as_mut().unwrap();
        vm.procs = self.processes;
        w.tick = self.tick;
        w.view = self.view;
        w.camera = self.camera;
        w.player = self.player;
        w.score = self.score;
        w.peds = self.peds;
        w.service = self.service;
        let view = w.view_now();
        let t = &mut w.traffic;
        let original = t.cars[..t.n].to_vec();
        assert!(self.cars.len() <= t.cars.len());
        t.n = self.cars.len();
        for (dst, src) in t.cars.iter_mut().zip(self.cars) {
            *dst = match src {
                Vehicle::Local(id) => original.iter().find(|c| c.serial == id).unwrap().clone(),
                Vehicle::Dynamic(c) => *c,
            };
        }
        t.set_view(view);
        t.claim_top = self.claims.len();
        t.claims[..t.claim_top].copy_from_slice(&self.claims);
        t.seed = self.seed;
        t.spawn_wait = self.spawn_wait;
        t.tick = self.traffic_tick;
        t.route_turn = self.route_turn;
        t.next_serial = self.next_serial;
        t.pl_still = self.pl_still;
        t.set_wanted(w.score.level, false);
        t.count_cops();
        t.cop_countdown = self.cop_countdown;
        t.cop_spawn_cool = self.cop_spawn_cool;
        t.rb_zone = self.rb_zone;
        t.rb_timer = self.rb_timer;
        t.rb_check = self.rb_check;
        t.honk_rng = self.honk_rng;
    }
}

#[test]
#[ignore = "requires original GTA data"]
fn sanb_idle() {
    let mut w = city();
    let bytes = include_bytes!("../../tests/fixtures/sanb_idle.state");
    let state: Pursuit = bincode::options()
        .with_limit(bytes.len() as u64)
        .deserialize(bytes)
        .unwrap();
    state.apply(&mut w);
    assert_eq!(w.tick, 32_378);
    assert_eq!(w.player.block(), (138, 90));
    assert_eq!(w.traffic.n_cop_chasing, 5);
    let mut arrived = None;
    let mut dismounted = None;
    let initial = w.traffic.next_serial;
    let released = w.traffic.stat_cops_released;
    let mut spawns = std::collections::BTreeMap::new();
    let mut stalled = 0;
    let mut closest = i32::MAX;
    let mut times = Vec::new();
    for tick in 1..=120 * crate::clock::SIM_HZ_NUM / crate::clock::SIM_HZ_DEN {
        let start = std::time::Instant::now();
        w.step(TickInput::new(Buttons::NONE));
        times.push(start.elapsed());
        stalled = stalled.max(w.traffic.pursuits.max_stall());
        assert_eq!(w.score.level, 4, "wanted level changed at tick {}", w.tick);
        let (px, py) = w.player.block();
        for c in &w.traffic.cars[..w.traffic.n] {
            let (x, y) = c.block();
            if c.cop == 2 && !c.done {
                if c.serial > initial {
                    spawns.entry(c.serial).or_insert((x, y, c.layer));
                }
                if c.layer == w.player.layer {
                    closest = closest.min((x - px).abs().max((y - py).abs()));
                }
            }
            if c.cop == 2
                && !c.done
                && c.layer == w.player.layer
                && (x - px).abs().max((y - py).abs()) <= super::COP_NEAR_FOOT
                && w.traffic.clear_approach(&w.map, x, y)
            {
                arrived.get_or_insert((tick, c.serial));
            }
            if let Some((_, serial)) = arrived
                && serial == c.serial
                && c.abandoned
                && !c.wrecked
            {
                dismounted.get_or_insert(tick);
            }
        }
        if let Some(exit) = dismounted
            && w.peds.p.iter().any(|p| {
                p.alive
                    && !p.corpse
                    && p.cop
                    && p.layer == w.player.layer
                    && ((p.x >> super::BS) as i32 - px)
                        .abs()
                        .max(((p.y >> super::BS) as i32 - py).abs())
                        <= 2
            })
        {
            times.sort_unstable();
            println!(
                "sanb_idle: arrival {arrived:?}, exit {exit}, officer within two blocks at tick {tick}, nearest car {closest} blocks, longest stall {stalled} ticks, released {}, new cars {spawns:?}, median {:?}, p99 {:?}, max {:?}",
                w.traffic.stat_cops_released - released,
                times[times.len() / 2],
                times[times.len() * 99 / 100],
                times.last().unwrap()
            );
            return;
        }
    }
    panic!("No officer reached the player. Arrival {arrived:?}, exit {dismounted:?}");
}
