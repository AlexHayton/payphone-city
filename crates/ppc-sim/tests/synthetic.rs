//! The simulation on small maps built in memory: no game data needed, so
//! these run with plain `cargo test`.
//!
//! The behaviour itself is checked against AmiGTA1 by `cargo oracle-test`;
//! these tests guard the rules on maps whose every block is known.

use ppc_formats::cmp::{Block, Cmp, CmpBuilder};
use ppc_formats::style::{CarDoor, CarInfo};
use ppc_sim::input::{Buttons, InputLog, TickInput};
use ppc_sim::map::{SimMap, WallTiles};
use ppc_sim::replay::{self, RunOptions};
use ppc_sim::script::Script;
use ppc_sim::vehicle::body_blocked;
use ppc_sim::view::SimView;
use ppc_sim::world::{Doing, ModelState, Start, World};

const ROAD: u16 = 0x20;
const PAVEMENT: u16 = 0x30;
const FIELD: u16 = 0x40;
const BUILDING: u16 = 0x50;
const FLAT: u16 = 0x80;
const RAILWAY: u8 = 0x80;

fn block(type_map: u16) -> Block {
    Block {
        type_map,
        ..Block::default()
    }
}

/// A floor on layer 1 under a road on layer 2, over a rectangle of blocks.
fn street(b: &mut CmpBuilder, xs: std::ops::Range<u8>, ys: std::ops::Range<u8>) {
    let floor = Block {
        faces: [0, 0, 0, 0, 1],
        ..Block::default()
    };
    for x in xs {
        for y in ys.clone() {
            b.set(x, y, 1, floor).set(x, y, 2, block(ROAD));
        }
    }
}

/// A saloon with plausible numbers: thrust 15 over mass 10, one door.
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
            rpx: 24,
            object: 9,
            delta: 7,
        }],
    }
}

/// A bus: as tall as the table's buses (24), too tall to vault.
fn bus() -> CarInfo {
    CarInfo {
        width: 40,
        length: 120,
        vert: 24,
        model: 1,
        doors: vec![CarDoor {
            rpy: 50,
            rpx: 27,
            object: 9,
            delta: 7,
        }],
        ..saloon()
    }
}

/// The car table: a saloon (model 0) and a bus (model 1).
fn world(b: &CmpBuilder, start: Start) -> World {
    let cmp = Cmp::parse(&b.build()).unwrap();
    let mut w = World::new(
        SimMap::new(cmp, WallTiles::gta(1)),
        vec![saloon(), bus()],
        SimView::GAME,
        start,
    );
    w.drain_log();
    w
}

/// The `i`th car standing in the street.
fn standing(w: &World, i: usize) -> ppc_sim::traffic::Car {
    w.traffic.standing().nth(i).unwrap().clone()
}

fn press(b: Buttons) -> TickInput {
    TickInput::new(b)
}

fn run(w: &mut World, b: Buttons, ticks: u32) {
    for _ in 0..ticks {
        w.step(press(b));
    }
}

fn log_has(w: &mut World, text: &str) -> bool {
    w.drain_log().iter().any(|l| l.text.contains(text))
}

fn south(bx: i32, by: i32) -> Start {
    Start {
        bx,
        by,
        angle: None,
    }
}

#[test]
fn player_stops_at_a_building() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 10..20, 10..20);
    b.set(15, 14, 2, block(BUILDING));
    let mut w = world(&b, south(15, 11));
    assert_eq!(w.player.layer, 2);
    run(&mut w, Buttons::UP, 200);
    let (bx, by) = w.player.block();
    assert_eq!(
        (bx, by),
        (15, 13),
        "stopped on the block before the building"
    );
    assert!(w.player.blocked_y);
    // Backing off works: half pace, 0.65 px a tick.
    run(&mut w, Buttons::DOWN, 100);
    assert!(w.player.block().1 < 13);
}

#[test]
fn player_slides_along_a_wall() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 10..20, 10..20);
    for x in 10..20 {
        b.set(x, 14, 2, block(BUILDING));
    }
    // Facing south-east, into a wall running east-west: he slides east.
    let mut w = world(
        &b,
        Start {
            bx: 12,
            by: 12,
            angle: Some(96),
        },
    );
    let x0 = w.player.x;
    run(&mut w, Buttons::UP, 150);
    assert!(w.player.blocked_y && !w.player.blocked_x);
    assert!(w.player.x > x0 + (20 << 16), "slid east");
    assert_eq!(w.player.block().1, 13);
}

#[test]
fn player_climbs_a_ramp_to_the_layer_above() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..30, 13..18);
    // A 7 degree ramp rising east over x 11..18 on layer 2 (slopes 33..40),
    // then road on layer 3 over the street.
    for (i, x) in (11..19).enumerate() {
        let mut r = block(ROAD);
        r.type_map |= (33 + i as u16) << 8;
        b.set(x, 15, 2, r);
    }
    for x in 19..25 {
        b.set(x, 15, 3, block(ROAD));
    }
    let mut w = world(
        &b,
        Start {
            bx: 9,
            by: 15,
            angle: Some(64),
        },
    );
    run(&mut w, Buttons::UP, 350);
    assert_eq!(w.player.layer, 3, "on the road above");
    assert!(log_has(&mut w, "player: layer 2 -> 3 at (19,15)"));
}

#[test]
fn fences_stop_walkers() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 10..20, 10..20);
    // A fence on the north edge of (15,14): style 1's solid tile 46.
    let mut fence = block(ROAD | FLAT);
    fence.faces = [0, 0, 46, 0, 0];
    b.set(15, 14, 2, fence);
    let mut w = world(&b, south(15, 11));
    run(&mut w, Buttons::UP, 200);
    assert_eq!(w.player.block().1, 13, "held at the fence");
    // Without the fence list, the same map lets him through.
    let cmp = Cmp::parse(&b.build()).unwrap();
    let mut open = World::new(
        SimMap::new(cmp, WallTiles::NONE),
        vec![],
        SimView::GAME,
        south(15, 11),
    );
    run(&mut open, Buttons::UP, 200);
    assert!(open.player.block().1 > 14);
}

#[test]
fn a_door_wall_stops_walkers_until_it_opens() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 10..20, 10..20);
    b.set(15, 15, 2, block(BUILDING));
    let mut w = world(&b, south(15, 11));
    // A shut door on the north edge of (15,14), held through an edit next
    // to it, which works the grids round it out again.
    w.map.set_door_wall(15, 14, 2, true, true);
    w.map.set_block(16, 14, 2, block(ROAD));
    run(&mut w, Buttons::UP, 200);
    assert_eq!(w.player.block().1, 13, "held at the door");
    // Open, and the building beyond made field: he walks into it.
    w.map.set_door_wall(15, 14, 2, true, false);
    assert!(!w.map.walkable(15, 15, 2));
    w.map.set_block(15, 15, 2, block(FIELD));
    assert!(w.map.walkable(15, 15, 2));
    run(&mut w, Buttons::UP, 200);
    assert!(w.player.block().1 > 14);
}

#[test]
fn missing_pavement_is_pavement() {
    let mut b = CmpBuilder::new(1);
    let floor = Block {
        faces: [0, 0, 0, 0, 1],
        ..Block::default()
    };
    for x in 10..13 {
        for y in 10..13 {
            b.set(x, y, 1, floor);
            if (x, y) != (11, 11) {
                b.set(x, y, 2, block(PAVEMENT));
            }
        }
    }
    let cmp = Cmp::parse(&b.build()).unwrap();
    let map = SimMap::new(cmp, WallTiles::NONE);
    assert!(map.block(11, 11, 2).is_none());
    assert!(
        map.walkable(11, 11, 2),
        "the hole in the pavement is pavement"
    );
}

#[test]
fn car_drives_and_stops_at_a_wall() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..40);
    for x in 5..25 {
        b.set(x, 30, 2, block(BUILDING));
    }
    let mut w = world(&b, south(15, 8));
    w.put_in_car(0, 15, 8, 128);
    assert_eq!(w.doing, Doing::Driving);
    run(&mut w, Buttons::UP, 300);
    let d = w.driven.as_ref().unwrap();
    let v = &d.veh;
    assert!(v.damage > 0, "the wall cost bodywork");
    assert!(v.dmg_bits != 0, "and dented a panel");
    assert!((v.oy >> 21) < 30, "never inside the building");
    assert!(!body_blocked(
        &w.map,
        d.layer,
        v.ox,
        v.oy,
        v.angle(),
        v.len / 2,
        v.wid / 2
    ));
    assert!(log_has(&mut w, "car: wall hit"));
}

#[test]
fn reverse_gear_stops_the_car_and_backs_it_up() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..60);
    let mut w = world(&b, south(15, 8));
    w.put_in_car(0, 15, 8, 128);
    run(&mut w, Buttons::UP, 100);
    let fast = w.driven.as_ref().unwrap().veh.vy;
    assert!(fast > 0, "moving south");
    // No foot brake: the reverse gear slows it, stops it and backs it up.
    let furthest = w.driven.as_ref().unwrap().veh.oy;
    run(&mut w, Buttons::DOWN, 150);
    let v = &w.driven.as_ref().unwrap().veh;
    assert!(v.vy < 0, "now reversing north");
    assert!(v.oy < furthest);
}

#[test]
fn get_into_a_parked_car_and_out() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    // Facing south, its door (east) faces him: a plain walk to it.
    w.park(0, -20, 0, 128);
    w.step(press(Buttons::ENTER));
    assert!(matches!(w.doing, Doing::Entering(e) if e.over.is_none()));
    run(&mut w, Buttons::NONE, 100);
    assert_eq!(w.doing, Doing::Driving);
    assert_eq!(w.traffic.standing().count(), 0);
    w.step(press(Buttons::ENTER));
    assert!(matches!(w.doing, Doing::Exiting(_)));
    run(&mut w, Buttons::NONE, 60);
    assert_eq!(w.doing, Doing::OnFoot);
    assert_eq!(w.traffic.standing().count(), 1, "the car is parked again");
    // And he cannot walk through it.
    let car = standing(&w, 0);
    w.player.x = (car.x - (40 << 16)) as i32;
    w.player.y = car.y as i32;
    w.player.angle = 64;
    run(&mut w, Buttons::UP, 60);
    assert!(
        i64::from(w.player.x) < car.x - (8 << 16),
        "held off the car's side"
    );
}

#[test]
fn nyc_arrowped_tracks_the_ped_after_the_script_moves_on() {
    use ppc_sim::mission::{Vm, vm::Follows};

    // Section 1's declaration and labels, skipping the intervening bank job.
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n252 1 (8224,9056,256) FUTUREPED 0 512\n-1\n\
        274 PED_ON 252 320 -1 136 13\n320 ARROWPED 252 321 -1 0 37\n321 DONOWT 0 0 0 0 0\n-1\n";
    let mut vm = Vm::new(&ppc_formats::mission::parse(text.as_bytes()).unwrap()[0]);
    let mut w = world(&CmpBuilder::new(1), south(128, 141));
    vm.run_frame(&mut w);
    let slot = usize::try_from(vm.decls[0].handle).unwrap();
    let ped = w.peds.p[slot];
    assert!(ped.alive && ped.mission);
    assert_eq!((ped.angle, ped.remap), (128, 136));
    vm.run_frame(&mut w);
    assert_eq!(vm.running()[0].1, 321);
    assert_eq!(w.score.score, 37);
    let arrow = vm.arrow.unwrap();
    assert_eq!(arrow.follows, Follows::Ped(slot));
    assert_eq!(arrow.target, [8224 << 16, 9056 << 16, 254 << 16]);
    w.peds.p[slot].x += 64 << 15;
    vm.run_frame(&mut w);
    let moved = vm.arrow.unwrap();
    assert_eq!(moved.target[0], 8288 << 16);
    assert_ne!(arrow.at, moved.at);
    assert_eq!(w.score.score, 37);
}

#[test]
fn remap_ped_targets_the_spawned_pedestrian_after_a_checkpoint() {
    use ppc_sim::mission::Vm;

    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        249 1 (8224,9056,256) FUTUREPED 0 512\n\
        250 1 (8224,9056,256) FUTUREPED 0 512\n-1\n\
        774 PED_ON 249 775 -1 140 0\n775 PED_ON 250 776 -1 145 0\n\
        776 REMAP_PED 249 780 -1 136 37\n777 END 0 0 0 0 0\n\
        780 REMAP_PED 249 781 -1 -1 5\n781 REMAP_PED 999 782 -1 147 7\n\
        782 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let b = CmpBuilder::new(1);
    let mut w = world(&b, south(128, 141));
    let mut vm = Vm::new(section);
    vm.run_frame(&mut w);
    vm.run_frame(&mut w);
    let target = vm.decls[0].handle as usize;
    let other = vm.decls[1].handle as usize;
    w.mission = Some(Box::new(vm));
    let saved = w.checkpoint().unwrap();
    for replace in [false, true] {
        let mut w = world(&b, south(128, 141));
        w.restore_checkpoint(&saved).unwrap();
        let mut vm = w.mission.take().unwrap();
        if replace {
            let serial = w.peds.p[target].serial;
            assert!(w.peds.take_mission(serial));
            let next = w.peds.spawn_mission(0, 0, 0, 0).unwrap();
            assert_ne!(serial, next);
            assert_eq!(w.peds.p[target].serial, next);
            assert!(w.peds.set_remap(next, 140));
        }
        let expected = if replace { 140 } else { 136 };
        vm.run_frame(&mut w);
        assert_eq!(vm.running()[0].1, 780);
        assert_eq!(w.score.score, 37);
        vm.run_frame(&mut w);
        vm.run_frame(&mut w);
        assert_eq!(vm.running()[0].1, 782);
        assert_eq!(w.score.score, 49);
        assert_eq!(w.peds.p[target].remap, expected);
        assert_eq!(w.peds.p[other].remap, 145);
    }
}

/// All pavement, blocks 5..45 each way, with a pool of water at blocks
/// x 28..30, y 32..34: the `ped_decls` probe level 100 blocks nearer the
/// corner.
fn ped_arena() -> CmpBuilder {
    let mut b = CmpBuilder::new(1);
    let floor = Block {
        faces: [0, 0, 0, 0, 1],
        ..Block::default()
    };
    for x in 5..45 {
        for y in 5..45 {
            if (28..30).contains(&x) && (32..34).contains(&y) {
                b.set(x, y, 2, block(0x10));
            } else {
                b.set(x, y, 1, floor).set(x, y, 2, block(PAVEMENT));
            }
        }
    }
    b
}

/// A block's centre in the original's pixels, as declarations give it.
fn px(block: i32) -> i32 {
    block * 64 + 32
}

/// The world's slot for the script's pedestrian `label`.
fn ped_slot(w: &World, label: i32) -> usize {
    let vm = w.mission.as_ref().unwrap();
    let d = vm.decls.iter().find(|d| d.label == label).unwrap();
    usize::try_from(d.handle).unwrap_or_else(|_| panic!("{label} was not made"))
}

fn ped_block(w: &World, label: i32) -> (f64, f64) {
    let p = &w.peds.p[ped_slot(w, label)];
    (
        p.x as f64 / f64::from(1 << 21),
        p.y as f64 / f64::from(1 << 21),
    )
}

#[test]
fn ped_declarations_stand_from_the_start_as_the_originals_do() {
    use ppc_sim::peds::mode;
    use ppc_sim::score::kind;

    // The `ped_decls` probe level (ppc-tool probe-overlay ped_decls), 100
    // blocks nearer the corner, and what GTA8.EXE did with it
    // (docs/M6B_PROBES.md, PED declarations).
    let text = format!(
        "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         2 1 (27,29,4) PLAYER 1 256\n9 1 (27,29,4) TRIGGER 100 1\n\
         40 1 ({},{},256) PED 0 0 147\n\
         41 1 ({},{},256) PED 4 256 145\n\
         42 1 ({},{},256) PED 5 256 146 41\n\
         43 1 ({},{},256) PED 5 256 144 42\n\
         44 ({},{},256) PED 0 0 150\n\
         45 1 ({},{},256) PED 7 0 151\n\
         46 1 ({},{},256) PED 21 0 152\n\
         47 1 ({},{},256) PED 42 0 153\n\
         48 1 ({},{},256) PED 0 0 154\n\
         49 1 (352,210,256) PED 0 0 155\n-1\n\
         0 DONOWT 0 0 0 0 0\n100 DISABLE 9 0 0 0 0\n101 SURVIVE 0 0 0 25 0\n\
         102 IS_GOAL_DEAD 49 103 103 0 1000\n103 IS_GOAL_DEAD 48 104 104 0 2000\n\
         104 SURVIVE 0 0 0 200 0\n105 IS_GOAL_DEAD 48 106 106 0 4000\n\
         106 IS_GOAL_DEAD 49 107 107 0 8000\n107 DONOWT 0 0 0 0 0\n-1\n",
        px(24),
        px(29),
        px(27),
        px(26),
        px(27) - 30,
        px(26),
        px(27) - 60,
        px(26),
        px(24),
        px(31),
        px(30),
        px(31),
        px(31),
        px(28),
        px(31),
        px(30),
        px(28),
        px(32),
    );
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut w = world(&ped_arena(), south(27, 29));
    w.load_section(section);
    assert!(w.start_mission());
    // Every one is made, the one without the `1` and the one off the map
    // too, in the remap he was given.
    for (label, remap) in (40..=49).zip([147, 145, 146, 144, 150, 151, 152, 153, 154, 155]) {
        assert_eq!(w.peds.p[ped_slot(&w, label)].remap, remap, "{label}");
    }
    // Types 21 and 42 are renumbered as CHANGE_PED_TYPE's are (24 and 44).
    assert_eq!(w.peds.kill_kind(ped_slot(&w, 46)), kind::TYPE_9);
    assert_eq!(w.peds.kill_kind(ped_slot(&w, 47)), kind::UNPAID);
    assert_eq!(w.peds.kill_kind(ped_slot(&w, 40)), kind::CIVILIAN);
    let start = [41, 45].map(|l| ped_block(&w, l));
    run(&mut w, Buttons::NONE, 300);
    // The standing stay; the leader walks off with his two behind him; the
    // type 7 runs from the player and keeps running.
    assert_eq!(ped_block(&w, 40), (24.5, 29.5));
    assert_ne!(ped_block(&w, 41), start[0], "the leader walks");
    for (a, b) in [(41, 42), (42, 43)] {
        let ((ax, ay), (bx, by)) = (ped_block(&w, a), ped_block(&w, b));
        assert!(
            (ax - bx).abs().max((ay - by).abs()) < 1.0,
            "{b} keeps behind {a}"
        );
    }
    let flee = &w.peds.p[ped_slot(&w, 45)];
    assert_eq!(flee.mode, mode::FLEE);
    let (fx, fy) = ped_block(&w, 45);
    let away = |(x, y): (f64, f64)| (x - 27.5).abs().max((y - 29.5).abs());
    assert!(
        away((fx, fy)) > away(start[1]) + 2.0,
        "45 runs: {:?}",
        (fx, fy)
    );
    // The water's dead at both checks, the one off the map at neither.
    // The script runs a game frame every other tick: its two waits are
    // 25 and 200 of them.
    run(&mut w, Buttons::NONE, 200);
    let vm = w.mission.as_ref().unwrap();
    assert!(
        vm.running().iter().any(|r| r.1 == 107),
        "{:?}",
        vm.running()
    );
    assert_eq!(w.score.score, 2000 + 4000);
    assert!(w.peds.p[ped_slot(&w, 49)].alive, "off the map, he stands");
}

#[test]
fn ped_on_gives_the_futureped_type_after_its_goal_as_the_original_does() {
    use ppc_sim::peds::mode;
    use ppc_sim::score::kind;

    // The `ped_on_types` probe level (ppc-tool probe-overlay ped_on_types),
    // 100 blocks nearer the corner, and what GTA8.EXE did with it
    // (docs/M6B_PROBES.md, PED_ON types): each FUTUREPED's first number is
    // his type, after the goal PED_ON's p5 names (2, the PLAYER, or none).
    let text = format!(
        "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         2 1 (27,29,4) PLAYER 1 256\n9 1 (27,29,4) TRIGGER 100 1\n\
         40 1 ({},{},256) FUTUREPED 0 0\n\
         41 1 ({},{},256) FUTUREPED 7 0\n\
         42 1 ({},{},256) FUTUREPED 7 0\n\
         43 1 ({},{},256) FUTUREPED 23 0\n\
         44 1 ({},{},256) FUTUREPED 46 0\n\
         45 1 ({},{},256) FUTUREPED 9 0\n-1\n\
         0 DONOWT 0 0 0 0 0\n100 DISABLE 9 0 0 0 0\n\
         101 PED_ON 40 0 0 147 2\n102 PED_ON 41 0 0 145 2\n\
         103 PED_ON 42 0 0 146 0\n104 PED_ON 43 0 0 144 2\n\
         105 PED_ON 44 0 0 150 2\n106 PED_ON 45 0 0 151 0\n\
         107 DONOWT 0 0 0 0 0\n-1\n",
        px(21),
        px(29),
        px(33),
        px(29),
        px(27),
        px(23),
        px(19),
        px(21),
        px(35),
        px(36),
        px(19),
        px(36),
    );
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut w = world(&ped_arena(), south(27, 29));
    w.load_section(section);
    assert!(w.start_mission());
    // The script runs a line every other tick.
    run(&mut w, Buttons::NONE, 20);
    for (label, remap) in (40..=45).zip([147, 145, 146, 144, 150, 151]) {
        assert_eq!(w.peds.p[ped_slot(&w, label)].remap, remap, "{label}");
    }
    // Renumbered as CHANGE_PED_TYPE's are: 23 is 27 and 46 is 47; 9 is 34,
    // which pays as a passer-by.
    assert_eq!(w.peds.kill_kind(ped_slot(&w, 43)), kind::TYPE_9);
    assert_eq!(w.peds.kill_kind(ped_slot(&w, 44)), kind::UNPAID);
    assert_eq!(w.peds.kill_kind(ped_slot(&w, 45)), kind::CIVILIAN);
    let near = |(x, y): (f64, f64)| (x - 27.5).abs().max((y - 29.5).abs());
    let start = [41, 42, 44].map(|l| near(ped_block(&w, l)));
    run(&mut w, Buttons::NONE, 300);
    // Type 0 and type 9 with no goal stand where they were made.
    assert_eq!(ped_block(&w, 40), (21.5, 29.5));
    assert_eq!(ped_block(&w, 45), (19.5, 36.5));
    // Type 7 runs from the player, with the player as goal or none.
    for (label, from) in [(41, start[0]), (42, start[1])] {
        let p = &w.peds.p[ped_slot(&w, label)];
        assert_eq!(p.mode, mode::FLEE, "{label}");
        let at = ped_block(&w, label);
        assert!(near(at) > from + 2.0, "{label} runs: {at:?}");
    }
    // The player's gunman (46) walks to him.
    let at = ped_block(&w, 44);
    assert!(near(at) < start[2] - 2.0, "44 closes in: {at:?}");
}

#[test]
fn change_ped_type_makes_gunmen_and_fleers_and_keeps_them_across_a_checkpoint() {
    use ppc_sim::peds::mode;
    use ppc_sim::score::kind;

    // [102]'s gunmen: `CHANGE_PED_TYPE <ped> 0 -1 22 <PLAYER>`; a ped who
    // flees from the player (type 7); one who follows another (type 5);
    // one who walks to a car (type 2) and one worth 500 (type 12).
    let text = format!(
        "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         2 1 (27,29,4) PLAYER 1 256\n20 1 (33,29,4) PARKED 0 0\n\
         300 1 ({},{},256) FUTUREPED 0 0\n301 1 ({},{},256) FUTUREPED 0 0\n\
         302 1 ({},{},256) FUTUREPED 0 0\n303 1 ({},{},256) FUTUREPED 0 0\n\
         304 1 ({},{},256) FUTUREPED 0 0\n-1\n\
         10 PED_ON 300 0 -1 0 0\n11 PED_ON 301 0 -1 0 0\n12 PED_ON 302 0 -1 0 0\n\
         13 PED_ON 303 0 -1 0 0\n14 PED_ON 304 0 -1 0 0\n\
         15 CHANGE_PED_TYPE 300 0 -1 22 2\n16 CHANGE_PED_TYPE 301 0 -1 7 2\n\
         17 CHANGE_PED_TYPE 302 0 -1 5 300\n18 CHANGE_PED_TYPE 303 0 -1 2 20\n\
         19 CHANGE_PED_TYPE 304 0 -1 12 0\n20 DONOWT 0 0 0 0 0\n-1\n",
        px(30),
        px(29),
        px(28),
        px(30),
        px(24),
        px(26),
        px(30),
        px(27),
        px(22),
        px(22),
    );
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let fresh = || {
        let mut w = world(&ped_arena(), south(27, 29));
        w.load_section(section);
        assert!(w.start_mission());
        w
    };
    let mut w = fresh();
    for _ in 0..30 {
        w.step(TickInput::default());
    }
    let vm = w.mission.as_ref().unwrap();
    assert_eq!(vm.running()[0].1, 20, "every change takes p2");
    let slot = |w: &World, l: i32| ped_slot(w, l);
    assert_eq!(w.peds.kill_kind(slot(&w, 300)), kind::TYPE_9);
    assert_eq!(w.peds.kill_kind(slot(&w, 301)), kind::CIVILIAN);
    assert_eq!(w.peds.kill_kind(slot(&w, 304)), kind::AI_48);
    assert_eq!(
        w.peds.p[slot(&w, 304)].mode,
        mode::MISSION,
        "type 12 stands"
    );
    let saved = w.checkpoint().unwrap();
    for restored in [false, true] {
        let mut w = if restored {
            let mut w = fresh();
            w.restore_checkpoint(&saved).unwrap();
            assert_eq!(w.peds.kill_kind(slot(&w, 304)), kind::AI_48, "TYP1");
            w
        } else {
            w.clone()
        };
        w.drain_log();
        let from = ped_block(&w, 301);
        run(&mut w, Buttons::NONE, 200);
        assert!(log_has(&mut w, "ped: gunman"), "restored: {restored}");
        let (fx, fy) = ped_block(&w, 301);
        assert!(
            (fx - 27.5).abs().max((fy - 29.5).abs()) > 4.0,
            "the type 7 runs: {:?} from {:?}",
            (fx, fy),
            from
        );
        assert_eq!(w.peds.p[slot(&w, 301)].mode, mode::FLEE);
        let ((gx, gy), (lx, ly)) = (ped_block(&w, 302), ped_block(&w, 300));
        assert!(
            (gx - lx).abs().max((gy - ly).abs()) < 1.0,
            "302 keeps behind 300"
        );
        let car = w.traffic.standing().find(|c| c.mission).unwrap();
        assert!(
            w.traffic.has_driver(car.serial),
            "303 boarded the parked car"
        );
        let vm = w.mission.as_ref().unwrap();
        assert_eq!(vm.decls.iter().find(|d| d.label == 303).unwrap().handle, -1);
    }
}

/// A world on `ped_arena` running `[1]` with the player at (27,29) and
/// the declarations and commands given, its script started.
fn ped_scene(decls: &str, cmds: &str) -> World {
    let text =
        format!("[1]\nT, 22, nyc.cmp, 0,\n1 1\n2 1 (27,29,4) PLAYER 1 256\n{decls}-1\n{cmds}-1\n");
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut w = world(&ped_arena(), south(27, 29));
    w.load_section(section);
    assert!(w.start_mission());
    w
}

/// Step `ticks`, counting the gunmen's shots by the log.
fn count_shots(w: &mut World, ticks: u32) -> usize {
    let mut n = 0;
    for _ in 0..ticks {
        w.step(TickInput::default());
        n += w
            .drain_log()
            .iter()
            .filter(|l| l.text.contains("ped: gunman"))
            .count();
    }
    n
}

#[test]
fn a_flamethrower_guard_puffs_from_afar_and_a_closing_one_burns_the_player() {
    use ppc_sim::weapons::Kind;
    // `ped_weapon.probe`: a type 21 and a type 24, each three blocks east
    // of the player and given `PED_WEAPON 4` after his type, as the stock
    // scripts order it.
    let scene = |ty: i32| {
        let mut w = ped_scene(
            &format!("300 1 ({},{},256) FUTUREPED 0 0\n", px(30), px(29)),
            &format!(
                "10 PED_ON 300 0 -1 0 0\n11 CHANGE_PED_TYPE 300 0 -1 {ty} 2\n\
                 12 PED_WEAPON 300 0 -1 4 0\n13 DONOWT 0 0 0 0 0\n"
            ),
        );
        run(&mut w, Buttons::NONE, 20);
        assert_eq!(w.peds.p[ped_slot(&w, 300)].weapon, 4);
        w.drain_log();
        w
    };
    let flames = |w: &World| {
        w.weapons
            .shots
            .iter()
            .filter(|s| s.alive && s.kind == Kind::Flame && s.owner.is_some())
            .count()
    };

    // Standing, he puffs once about every 2.2 s, and from three blocks the
    // puff goes out before it reaches the player.
    let mut w = scene(21);
    let health = w.health;
    let mut seen = 0;
    let mut shots = 0;
    for _ in 0..600 {
        shots += count_shots(&mut w, 1);
        seen = seen.max(flames(&w));
    }
    assert!(
        (5..=6).contains(&shots),
        "one puff every 110 ticks: {shots}"
    );
    assert!(seen > 0, "he fires flames");
    assert_eq!((w.burning, w.health), (0, health), "out of reach");
    assert!((ped_block(&w, 300).0 - 30.5).abs() < 0.1, "he stands");

    // Closing in, he stops half a block off and streams; the player burns.
    let mut w = scene(24);
    let health = w.health;
    let mut burnt = false;
    for _ in 0..400 {
        count_shots(&mut w, 1);
        burnt |= w.burning > 0;
    }
    let gx = ped_block(&w, 300).0;
    let sx = f64::from(w.player.x) / f64::from(1 << 21);
    assert!(gx - sx <= 0.5 + 0.05, "half a block off: {gx} vs {sx}");
    assert!(burnt, "the stream sets him alight");
    assert!(w.health < health);
    let stream = count_shots(&mut w, 100);
    assert!(stream >= 40, "a puff every other tick close in: {stream}");
}

#[test]
fn a_friends_bullets_pass_through_the_player_to_kill_his_goal() {
    use ppc_sim::peds::Killer;
    // A guard two blocks east of the player fires west at a man two blocks
    // west of him, through him. A friend's guard (43, excellent) does not
    // hurt the player and kills the man; the enemy's (23) hits the player.
    let scene = |ty: i32| {
        let mut w = ped_scene(
            &format!(
                "300 1 ({},{},256) FUTUREPED 0 0\n301 1 ({},{},256) FUTUREPED 0 0\n",
                px(29),
                px(29),
                px(25),
                px(29)
            ),
            &format!(
                "10 PED_ON 300 0 -1 0 0\n11 PED_ON 301 0 -1 0 0\n\
                 12 CHANGE_PED_TYPE 301 0 -1 0 0\n13 CHANGE_PED_TYPE 300 0 -1 {ty} 301\n\
                 14 DONOWT 0 0 0 0 0\n"
            ),
        );
        run(&mut w, Buttons::NONE, 20);
        w
    };
    let mut w = scene(43);
    let (guard, man) = (
        w.peds.p[ped_slot(&w, 300)].serial,
        w.peds.p[ped_slot(&w, 301)].serial,
    );
    assert_eq!(w.peds.aims.get(&guard), Some(&ppc_sim::peds::Aim::Ped(man)));
    let health = w.health;
    let shots = count_shots(&mut w, 400);
    assert!(shots > 0);
    assert_eq!(w.health, health, "a friend's bullets pass through him");
    assert_eq!(w.peds.killers.get(&man), Some(&Killer::Ped(guard)));
    assert!(w.peds.aims.is_empty(), "his goal dead, he lowers his gun");

    let mut w = scene(23);
    let health = w.health;
    count_shots(&mut w, 400);
    assert!(w.health < health, "the enemy's bullets hit him");
}

#[test]
fn a_friends_bullet_hits_the_players_car_before_his_goal() {
    let mut w = ped_scene(
        &format!(
            "300 1 ({},{},256) FUTUREPED 0 0\n301 1 ({},{},256) FUTUREPED 0 0\n",
            px(29),
            px(29),
            px(25),
            px(29)
        ),
        "10 PED_ON 300 0 -1 0 0\n11 PED_ON 301 0 -1 0 0\n\
         12 CHANGE_PED_TYPE 301 0 -1 0 0\n13 CHANGE_PED_TYPE 300 0 -1 43 301\n\
         14 DONOWT 0 0 0 0 0\n",
    );
    w.put_in_car(0, 27, 29, 0);
    run(&mut w, Buttons::NONE, 20);
    let (guard, man) = (
        w.peds.p[ped_slot(&w, 300)].serial,
        w.peds.p[ped_slot(&w, 301)].serial,
    );
    assert_eq!(w.peds.aims.get(&guard), Some(&ppc_sim::peds::Aim::Ped(man)));

    let damage = w.driven.as_ref().unwrap().veh.damage;
    assert!(count_shots(&mut w, 400) > 0);
    assert!(
        w.driven.as_ref().unwrap().veh.damage > damage,
        "the shot damages the car"
    );
    assert_eq!(w.peds.killers.get(&man), None, "the car blocks the shot");
}

#[test]
fn a_type_12_guard_shoots_at_his_car_across_a_checkpoint() {
    // `CHANGE_PED_TYPE <ped> 0 -1 12 <car>`: "Enemy Guard, shoots at
    // vehicle TARGET" (Carnage3D's `docs/ped.txt`). He stands two blocks
    // west of the car, with the player behind him.
    let decls = format!(
        "20 1 (33,29,4) PARKED 0 0\n300 1 ({},{},256) FUTUREPED 0 0\n",
        px(31),
        px(29)
    );
    let cmds = "10 PED_ON 300 0 -1 0 0\n11 CHANGE_PED_TYPE 300 0 -1 12 20\n\
                12 DONOWT 0 0 0 0 0\n";
    let mut w = ped_scene(&decls, cmds);
    run(&mut w, Buttons::NONE, 20);
    let guard = w.peds.p[ped_slot(&w, 300)].serial;
    let Some(&ppc_sim::peds::Aim::Car(car)) = w.peds.aims.get(&guard) else {
        panic!("he aims at the car: {:?}", w.peds.aims);
    };
    assert!(w.traffic.find_car(car).is_some());
    let saved = w.checkpoint().unwrap();
    let hash = w.hash();
    for restored in [false, true] {
        let mut w = if restored {
            let mut fresh = ped_scene(&decls, cmds);
            fresh.restore_checkpoint(&saved).unwrap();
            assert_eq!(
                fresh.peds.aims.get(&guard),
                Some(&ppc_sim::peds::Aim::Car(car)),
                "AIM1"
            );
            assert_eq!(fresh.hash(), hash, "the aim is in the hash");
            fresh
        } else {
            w.clone()
        };
        let health = w.health;
        let hits = w.weapons.stats.car;
        assert!(count_shots(&mut w, 300) > 0, "restored: {restored}");
        assert!(w.weapons.stats.car > hits, "his bullets hit the car");
        assert_eq!(w.health, health, "and not the player behind him");
    }
}

#[test]
fn a_flame_gunman_after_the_players_car_burns_its_bodywork_not_him() {
    use ppc_sim::peds::Goal;
    // A type 13 ("will chase the TARGET") whose goal is the car the player
    // sits in: he closes in on it as it is now, and his flames stop on the
    // bodywork.
    let mut w = world(&ped_arena(), south(27, 29));
    w.put_in_car(0, 27, 29, 128);
    let d = w.driven.as_ref().unwrap();
    let (car, x, y, layer) = (d.serial, d.veh.ox, d.veh.oy, w.player.layer);
    let g = w.peds.spawn_mission(x + (80 << 16), y, layer, 0).unwrap();
    assert!(w.peds.change_type(g, 13, Goal::Car { serial: car, x, y }));
    assert!(w.peds.set_weapon(g, 4));
    let damage = w.driven.as_ref().unwrap().veh.damage;
    let (mut shots, mut hurt, mut closest) = (0, false, i64::MAX);
    for _ in 0..300 {
        shots += count_shots(&mut w, 1);
        let Some(d) = w.driven.as_ref() else { break };
        hurt |= d.veh.damage > damage;
        assert_eq!(w.burning, 0, "the car keeps the flames off him");
        if let Some(p) = w.peds.p.iter().find(|p| p.alive && p.serial == g) {
            closest = closest.min((p.x - d.veh.ox).abs() >> 16);
        }
    }
    assert!(shots > 20, "he streams at the car: {shots}");
    assert!(closest < 48, "he closed in on the car: {closest} px");
    assert!(hurt, "the flames burn its bodywork");
}

/// A taxi: the style's model 22, which has a back door (a second door).
fn taxi() -> CarInfo {
    let door = |rpy, rpx| CarDoor {
        rpy,
        rpx,
        object: 9,
        delta: 7,
    };
    CarInfo {
        model: 22,
        width: 30,
        length: 64,
        doors: vec![door(23, 4), door(24, -7)],
        ..saloon()
    }
}

#[test]
fn dummy_drive_on_waits_for_the_assigned_driver_then_departs() {
    // [102] 825/826 order the walk and immediately wait. [202] polls
    // IS_PED_IN_CAR before issuing DUMMY_DRIVE_ON.
    for poll_first in [false, true] {
        let poll = if poll_first {
            "824 IS_PED_IN_CAR 139 0 824 0 0\n"
        } else {
            ""
        };
        let text = format!(
            "[102]\nT, 22, sanb.cmp, 0,\n1 1\n\
            2 1 (25,29,4) PLAYER 3280 256\n3280 1 (28,29,4) PARKED 0 0\n\
            139 1 (1984,1888,256) FUTUREPED 0 0\n140 1 (1824,1902,256) FUTUREPED 0 0\n\
            141 (0,0,0) DUMMY 0 0\n-1\n820 PED_ON 140 0 -1 148 0\n\
            821 PED_ON 139 0 -1 147 0\n823 CHANGE_PED_TYPE 139 0 -1 2 3280\n\
            {poll}826 DUMMY_DRIVE_ON 3280 828 831 0 10\n827 DONOWT 0 0 0 0 0\n\
            828 GET_DRIVER_INFO 3280 0 831 141 20\n829 IS_PED_IN_CAR 139 0 831 0 40\n\
            830 IS_PED_IN_CAR 140 831 832 -1 80\n831 DONOWT 0 0 0 0 0\n\
            832 DONOWT 0 0 0 0 0\n-1\n"
        );
        let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
        let fresh = || {
            let mut map = ped_arena();
            for x in 5..45 {
                map.set(x, 29, 2, block(ROAD | 0x08));
            }
            let mut w = world(&map, south(25, 29));
            w.load_section(section);
            assert!(w.start_mission());
            w
        };
        let mut w = fresh();
        run(&mut w, Buttons::NONE, 16);
        let line = |w: &World| w.mission.as_ref().unwrap().running()[0].1;
        assert_eq!(line(&w), if poll_first { 824 } else { 826 });
        assert_eq!(w.score.score, 0);
        let parked = w.traffic.standing().find(|c| c.mission).unwrap().clone();
        let saved = w.checkpoint().unwrap();
        let mut w = fresh();
        w.restore_checkpoint(&saved).unwrap();
        if poll_first {
            for _ in 0..250 {
                if line(&w) == 826 {
                    break;
                }
                run(&mut w, Buttons::NONE, 1);
            }
            assert_eq!(line(&w), 826);
            assert!(w.traffic.has_driver(parked.serial));
            let seated = w.checkpoint().unwrap();
            w = fresh();
            w.restore_checkpoint(&seated).unwrap();
            assert_eq!(w.checkpoint().unwrap(), seated);
        }
        for _ in 0..250 {
            if line(&w) == 832 {
                break;
            }
            run(&mut w, Buttons::NONE, 1);
        }
        assert_eq!(line(&w), 832);
        run(&mut w, Buttons::NONE, 45);
        assert_eq!(w.score.score, 70);
        let car = w.traffic.find_car(parked.serial).unwrap();
        assert_ne!((car.0, car.1), (parked.x, parked.y));
        assert!(w.peds.p.iter().any(|p| p.alive && p.remap == 148));
    }
}

#[test]
fn a_pedcar_trig_fires_once_its_man_boards_its_car_and_survives_a_checkpoint() {
    // [102]'s shape: `280 PEDCAR_TRIG 1500 165 162`. The job makes the man,
    // `ENABLE`s the trigger and orders him into the car (type 2), then polls
    // IS_PED_IN_CAR and drives off; the trigger's line blows the car up.
    let text = b"[102]\nT, 22, sanb.cmp, 0,\n1 1\n\
        2 1 (25,29,4) PLAYER 3280 256\n3280 1 (28,29,4) PARKED 0 0\n\
        139 1 (1984,1888,256) FUTUREPED 0 0\n\
        280 (0,0,0) PEDCAR_TRIG 1500 139 3280\n-1\n\
        820 PED_ON 139 0 -1 147 0\n822 ENABLE 280 0 0 0 0\n\
        823 CHANGE_PED_TYPE 139 0 -1 2 3280\n824 IS_PED_IN_CAR 139 0 824 0 0\n\
        826 DUMMY_DRIVE_ON 3280 827 827 0 0\n827 DONOWT 0 0 0 0 0\n\
        1500 DISABLE 280 0 0 0 0\n1501 SURVIVE 0 0 0 3 0\n\
        1505 EXPLODE_CAR 3280 0 0 0 35000\n1510 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text).unwrap()[0];
    let fresh = || {
        let mut map = ped_arena();
        for x in 5..45 {
            map.set(x, 29, 2, block(ROAD | 0x08));
        }
        let mut w = world(&map, south(25, 29));
        w.load_section(section);
        assert!(w.start_mission());
        w
    };
    let lines = |w: &World| {
        w.mission
            .as_ref()
            .unwrap()
            .running()
            .iter()
            .map(|j| j.1)
            .collect::<Vec<_>>()
    };
    let mut w = fresh();
    run(&mut w, Buttons::NONE, 8);
    // He is on his way: the job polls, and the trigger waits.
    assert_eq!(lines(&w), [824]);
    assert_eq!(w.score.score, 0);
    let parked = w.traffic.standing().find(|c| c.mission).unwrap().clone();
    let saved = w.checkpoint().unwrap();
    let mut w = fresh();
    w.restore_checkpoint(&saved).unwrap();
    let mut fired = false;
    for _ in 0..250 {
        if lines(&w).contains(&1501) {
            fired = true;
            break;
        }
        run(&mut w, Buttons::NONE, 1);
    }
    assert!(fired, "its line starts as he takes his seat");
    assert!(w.traffic.has_driver(parked.serial));
    for _ in 0..20 {
        if lines(&w).contains(&1510) {
            break;
        }
        run(&mut w, Buttons::NONE, 1);
    }
    // The job has sent the car off, and the trigger's line has blown it up.
    assert_eq!(lines(&w), [827, 1510]);
    assert_eq!(w.score.score, 35000);
}

#[test]
fn dummy_drive_on_waits_with_a_car_on_driver() {
    let text = b"[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        1 (12,15,4) FUTURECAR 0 0\n2 1 (8,12,4) PLAYER 1 256\n\
        3 (0,0,0) DUMMY 0 0\n-1\n10 CAR_ON 1 0 -1 0 1\n\
        11 GET_DRIVER_INFO 1 0 -1 3 2\n12 DUMMY_DRIVE_ON 1 13 13 0 10\n\
        13 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text).unwrap()[0];
    let mut w = world(&ped_arena(), south(8, 12));
    w.load_section(section);
    assert!(w.start_mission());
    run(&mut w, Buttons::NONE, 120);
    assert_eq!(w.mission.as_ref().unwrap().running()[0].1, 12);
    assert_eq!(w.score.score, 3);
}

#[test]
fn ped_back_walks_him_into_the_taxi_and_he_stays_across_checkpoints() {
    // Job 2's `333 PED_BACK 253 0 400 252` and the poll after it, on the
    // `ped_back` probe's layout: the man two blocks east of the taxi.
    let text = format!(
        "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         2 1 (25,29,4) PLAYER 1 256\n20 1 (28,29,4) PARKED 22 0\n\
         252 1 ({},{},256) FUTUREPED 0 0\n-1\n\
         10 PED_ON 252 0 -1 147 0\n11 PED_BACK 20 0 9 252 0\n\
         12 IS_PED_IN_CAR 252 13 12 22 1000\n13 DONOWT 0 0 0 0 0\n\
         9 DONOWT 0 0 0 0 0\n-1\n",
        px(30),
        px(29),
    );
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let fresh = || {
        let cmp = Cmp::parse(&ped_arena().build()).unwrap();
        let mut w = World::new(
            SimMap::new(cmp, WallTiles::gta(1)),
            vec![saloon(), bus(), taxi()],
            SimView::GAME,
            south(25, 29),
        );
        w.load_section(section);
        assert!(w.start_mission());
        w.drain_log();
        w
    };
    let at = |w: &World| w.mission.as_ref().unwrap().running()[0].1;
    let mut w = fresh();
    run(&mut w, Buttons::NONE, 10);
    assert!(log_has(&mut w, "pedestrian 252 goes to car 20"));
    assert_eq!(at(&w), 12, "an order: the poll waits for him");
    let (x0, _) = ped_block(&w, 252);
    run(&mut w, Buttons::NONE, 20);
    let (x1, _) = ped_block(&w, 252);
    assert!(x1 < x0, "he walks to the taxi: {x0} -> {x1}");
    // Saved on his way, he still gets there.
    let walking = w.checkpoint().unwrap();
    let mut w = fresh();
    w.restore_checkpoint(&walking).unwrap();
    w.drain_log();
    run(&mut w, Buttons::NONE, 200);
    assert!(log_has(&mut w, "pedestrian 252 gets into car 20"));
    assert_eq!(at(&w), 13);
    assert_eq!(w.score.score, 1000);
    let vm = w.mission.as_ref().unwrap();
    assert_eq!(vm.decls.iter().find(|d| d.label == 252).unwrap().handle, -1);
    assert!(
        !w.peds.p.iter().any(|p| p.alive && p.remap == 147),
        "out of the pool while he sits in it"
    );
    // Saved in his seat, he is still in it.
    let seated = w.checkpoint().unwrap();
    let mut w = fresh();
    w.restore_checkpoint(&seated).unwrap();
    assert_eq!(
        w.checkpoint().unwrap(),
        seated,
        "PAS1 comes back as it went"
    );
    assert!(
        !w.peds.p.iter().any(|p| p.alive && p.remap == 147),
        "and he is not put back on the street"
    );
}

#[test]
fn pixel_car_on_places_the_five_occupied_cars_from_section_103() {
    let text = "[103]\nT, 22, sanb.cmp, 0,\n1 1\n\
        200 (5728,5766,320) TARGET 9 512\n205 (5920,5766,320) TARGET 9 512\n\
        210 (6240,5766,320) TARGET 9 512\n215 (6048,5955,320) TARGET 9 0\n\
        220 (5920,5955,320) TARGET 9 0\n-1\n\
        290 PIXEL_CAR_ON 200 0 0 0 0\n300 PIXEL_CAR_ON 205 0 0 0 0\n\
        310 PIXEL_CAR_ON 210 0 0 0 0\n320 PIXEL_CAR_ON 215 0 0 0 0\n\
        330 PIXEL_CAR_ON 220 0 0 0 0\n340 LOCK_DOOR 215 350 0 0 25\n\
        350 SURVIVE 0 360 0 50 0\n360 PIXEL_CAR_ON 220 -1 0 3 11\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 87..101, 88..96);
    let mut w = world(&b, south(95, 94));
    w.cars[0].model = 9;
    w.load_section(section);
    assert!(w.start_mission());
    run(&mut w, Buttons::NONE, 30);
    assert_eq!(w.score.score, 25, "reached the marker at label 340");
    let cars: Vec<_> = w.traffic.standing().filter(|car| car.mission).collect();
    assert_eq!(cars.len(), 5);
    for (x, y, face, locked) in [
        (5728_i64, 5766_i64, 0, false),
        (5920, 5766, 0, false),
        (6240, 5766, 0, false),
        (6048, 5955, 128, true),
        (5920, 5955, 128, false),
    ] {
        let car = cars
            .iter()
            .find(|c| (c.x, c.y) == (x << 15, y << 15))
            .unwrap();
        assert_eq!(w.cars[car.model].model, 9);
        assert_eq!((car.face, car.locked), (face, locked));
        assert!(car.driver);
    }
    run(&mut w, Buttons::NONE, 100);
    assert_eq!(w.score.score, 36);
    let mut replacement = w
        .traffic
        .standing()
        .filter(|c| (c.x, c.y) == (5920 << 15, 5955 << 15));
    let car = replacement.next().unwrap();
    assert!(car.driver);
    assert_eq!(car.remap, 2);
    assert!(replacement.next().is_none());
}

#[test]
fn parked_pixels_on_places_both_section_103_cars_and_reaches_19500() {
    let text = "[103]\nT, 22, sanb.cmp, 0,\n1 1\n\
        6140 (7232,15680,256) TARGET 35 256\n6150 (7616,15936,256) TARGET 35 512\n\
        6160 (7411,15785,256) TARGET 35 128\n-1\n\
        18920 PARKED_PIXELS_ON 6140 0 0 0 0\n18930 PARKED_PIXELS_ON 6150 19500 0 0 0\n\
        19000 DONOWT 0 0 0 0 0\n19500 PARKED_PIXELS_ON 6160 19510 0 3 25\n\
        19510 LOCK_DOOR 6150 19520 0 0 0\n19520 SURVIVE 0 19530 0 40 0\n\
        19530 PARKED_PIXELS_ON 6160 19540 0 0 50\n19540 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 110..122, 242..253);
    let mut w = world(&b, south(115, 246));
    w.cars[0].model = 35;
    w.load_section(section);
    assert!(w.start_mission());
    run(&mut w, Buttons::NONE, 30);
    assert_eq!(w.score.score, 25);
    let cars: Vec<_> = w.traffic.standing().filter(|car| car.mission).collect();
    assert_eq!(cars.len(), 3);
    for (car, (x, y, face, remap, locked)) in cars.iter().zip([
        (7232_i64, 15680_i64, 64, -1, false),
        (7616, 15936, 0, -1, true),
        (7411, 15785, 96, 2, false),
    ]) {
        assert_eq!(w.cars[car.model].model, 35);
        assert_eq!((car.x, car.y), (x << 15, y << 15));
        assert_eq!((car.face, car.remap, car.locked), (face, remap, locked));
        assert!(!car.driver);
    }
    let checkpoint = w.checkpoint().unwrap();
    let mut restored = world(&b, south(115, 246));
    restored.cars[0].model = 35;
    restored.restore_checkpoint(&checkpoint).unwrap();
    run(&mut restored, Buttons::NONE, 200);
    assert_eq!(restored.score.score, 75);
    assert_eq!(restored.traffic.standing().count(), 3);
    let replacement = restored
        .traffic
        .standing()
        .find(|c| c.x == 7411 << 15)
        .unwrap();
    assert_eq!((replacement.y, replacement.remap), (15785 << 15, -1));
}

#[test]
fn enter_does_nothing_at_a_locked_car_until_unlock_door_across_a_checkpoint() {
    // SANB's getaway car ([102]): `602 PARKED_ON 136` / `16242 LOCK_DOOR 136`, and
    // `647 UNLOCK_DOOR 136` once it has stopped. A locked car beside him and
    // an unlocked one a little farther off, both in reach.
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         1 (16,15,4) FUTURECAR 0 512\n2 1 (15,15,4) PLAYER 1 256\n-1\n\
         10 PARKED_ON 1 0 0 0 0\n11 LOCK_DOOR 1 0 -1 -1 0\n\
         12 SURVIVE 0 0 0 100 0\n13 UNLOCK_DOOR 1 0 -1 -1 0\n\
         14 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let fresh = || {
        let mut w = world(&b, south(15, 15));
        w.park(0, -40, 0, 128);
        w.load_section(section);
        assert!(w.start_mission());
        w.drain_log();
        w
    };
    let mut w = fresh();
    run(&mut w, Buttons::NONE, 4);
    assert!(log_has(&mut w, "mission: car 1 locked"));
    assert_eq!(
        w.traffic.standing().filter(|c| c.locked).count(),
        1,
        "the script's car, and only it"
    );
    // Saved while it is locked, it is still locked.
    let saved = w.checkpoint().unwrap();
    let mut w = fresh();
    w.restore_checkpoint(&saved).unwrap();
    assert_eq!(w.traffic.standing().filter(|c| c.locked).count(), 1);
    w.drain_log();
    let at = (w.player.x, w.player.y);
    w.step(press(Buttons::ENTER));
    assert!(log_has(&mut w, "car: locked - cannot get in"));
    assert_eq!(w.doing, Doing::OnFoot, "nor for the other car");
    run(&mut w, Buttons::NONE, 20);
    assert_eq!((w.player.x, w.player.y), at, "he does not move");
    assert_eq!(w.traffic.standing().count(), 2);
    // Unlocked, Enter takes the script's car, the nearer.
    let mut ticks = 0;
    while !log_has(&mut w, "mission: car 1 unlocked") {
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(ticks < 400, "UNLOCK_DOOR never ran");
    }
    assert_eq!(w.traffic.standing().filter(|c| c.locked).count(), 0);
    w.step(press(Buttons::ENTER));
    assert!(matches!(w.doing, Doing::Entering(e) if e.mission));
    run(&mut w, Buttons::NONE, 200);
    assert_eq!(w.doing, Doing::Driving);
}

#[test]
fn set_no_collide_guards_the_scripts_car_until_set_collide_across_a_checkpoint() {
    // [202]'s `4320 PARKED_ON 1200` / `4322 LOCK_DOOR 1200` /
    // `4330 SET_NO_COLLIDE 1200`: the script's car takes no damage, which
    // the traffic's rams, bullets and fire already respect (`invuln`).
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         1 (16,15,4) FUTURECAR 0 512\n2 1 (15,15,4) PLAYER 1 256\n-1\n\
         10 PARKED_ON 1 0 0 0 0\n11 SET_NO_COLLIDE 1 0 -1 -1 0\n\
         12 SURVIVE 0 0 0 100 0\n13 SET_COLLIDE 1 0 -1 -1 0\n\
         14 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let fresh = || {
        let mut w = world(&b, south(15, 15));
        w.park(0, -40, 0, 128);
        w.load_section(section);
        assert!(w.start_mission());
        w.drain_log();
        w
    };
    let mut w = fresh();
    run(&mut w, Buttons::NONE, 4);
    assert!(log_has(&mut w, "mission: car 1 cannot be damaged"));
    assert_eq!(
        w.traffic.standing().filter(|c| c.invuln).count(),
        1,
        "the script's car, and only it"
    );
    // Saved while it is guarded, it is still guarded.
    let saved = w.checkpoint().unwrap();
    let mut w = fresh();
    w.restore_checkpoint(&saved).unwrap();
    assert_eq!(w.traffic.standing().filter(|c| c.invuln).count(), 1);
    w.drain_log();
    let mut ticks = 0;
    while !log_has(&mut w, "mission: car 1 can be damaged again") {
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(ticks < 400, "SET_COLLIDE never ran");
    }
    assert_eq!(w.traffic.standing().filter(|c| c.invuln).count(), 0);
}

/// Blocks between a car and the player, the longer way.
fn blocks_from_player(w: &World, c: &ppc_sim::traffic::Car) -> i64 {
    let (cx, cy) = (c.x >> 21, c.y >> 21);
    let (px, py) = (i64::from(w.player.x) >> 21, i64::from(w.player.y) >> 21);
    (cx - px).abs().max((cy - py).abs())
}

#[test]
fn hunton_sends_the_scripts_car_after_him_until_huntoff() {
    // [202]'s `3925 PARKED_ON 350` / `3926 DUMMYON 350` / `3927 HUNTON 350
    // 0 1 209 0` / `3933 SURVIVE 0 0 0 750 0` / `3934 HUNTOFF 350`. The
    // chase itself is the traffic's port of AmiGTA1's hunter.
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         1 (22,15,4) FUTURECAR 0 0\n2 1 (8,14,4) PLAYER 1 256\n-1\n\
         10 PARKED_ON 1 0 0 0 0\n11 DUMMYON 1 0 0 0 0\n\
         12 HUNTON 1 0 1 2 0\n13 SURVIVE 0 0 0 250 0\n\
         14 HUNTOFF 1 -1 -1 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    // A road west along row 15, toward him, and back east along row 16.
    for x in 5..25 {
        b.set(x, 15, 2, block(ROAD | 0x04));
        b.set(x, 16, 2, block(ROAD | 0x08));
    }
    let mut w = world(&b, south(8, 14));
    w.traffic.clear();
    w.load_section(section);
    assert!(w.start_mission());
    w.drain_log();
    let script_car = |w: &World| w.traffic.live().find(|c| c.mission).cloned();
    let mut ticks = 0;
    while !log_has(&mut w, "mission: car 1 hunts the player") {
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(ticks < 100, "HUNTON never ran");
    }
    let c = script_car(&w).expect("the script's car");
    assert_eq!(c.hunt, 1);
    let far = blocks_from_player(&w, &c);
    run(&mut w, Buttons::NONE, 300);
    let c = script_car(&w).expect("the script's car");
    assert_eq!(c.hunt, 1, "still hunting");
    let near = blocks_from_player(&w, &c);
    assert!(near < far, "it came after him: {far} blocks, then {near}");
    let mut ticks = 0;
    while !log_has(&mut w, "mission: car 1 stops hunting") {
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(ticks < 400, "HUNTOFF never ran");
    }
    let c = script_car(&w).expect("the script's car");
    assert_eq!(c.hunt, 0, "back to traffic");
}

#[test]
fn model_hunt_sends_kamikaze_model_cars_that_go_off_beside_him() {
    // [202]'s `1010 MODEL_HUNT 188 -1 0 3 0`, here with two cars: model
    // cars (47) with drivers and bombs, which blow up once near him
    // (the traffic's kamikaze fuse), and the process turns them off.
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         1 (10,8,4) FUTURECAR 0 0\n2 (22,22,4) FUTURECAR 0 0\n\
         3 1 (8,8,4) PLAYER 1 256\n-1\n\
         10 MODEL_HUNT 1 -1 0 2 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let cmp = Cmp::parse(&b.build()).unwrap();
    let mut cars: Vec<CarInfo> = (0..=47)
        .map(|m| CarInfo {
            model: m,
            ..saloon()
        })
        .collect();
    cars[1] = bus();
    let mut w = World::new(
        SimMap::new(cmp, WallTiles::gta(1)),
        cars,
        SimView::GAME,
        south(8, 8),
    );
    w.traffic.clear();
    w.load_section(section);
    assert!(w.start_mission());
    w.drain_log();
    run(&mut w, Buttons::NONE, 2);
    let hunters: Vec<_> = w.traffic.live().filter(|c| c.hunt == 3).cloned().collect();
    assert_eq!(hunters.len(), 2, "both hunt, kamikaze");
    assert!(
        hunters
            .iter()
            .all(|c| w.cars[c.model].model == 47 && !c.abandoned),
        "model cars, driven"
    );
    assert_eq!(
        w.bombs.iter().filter(|b| b.kind == 3).count(),
        2,
        "each has a bomb that goes off when he gets in"
    );
    let mut ticks = 0;
    while !log_has(&mut w, "mission: hunter 1 wrecked") {
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(ticks < 400, "the near hunter never went off");
    }
}

#[test]
fn dummyon_drives_the_parked_car_off_the_way_its_road_runs_and_get_driver_info_finds_him() {
    // [202]'s `4810 CAR_ON 1272` / `4820 DUMMYON 1272` / `4830
    // GET_DRIVER_INFO 1272 0 4830 1274`, which waits for a driver. The car
    // is parked facing north on a road that runs only east, so it sets
    // off east (AmiGTA1's `car_wake`).
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         1 (12,15,4) FUTURECAR 0 0\n2 1 (8,12,4) PLAYER 1 256\n\
         3 (8,12,4) DUMMY 0 0\n-1\n\
         10 PARKED_ON 1 0 0 0 0\n11 SURVIVE 0 0 0 5 0\n\
         12 DUMMYON 1 0 0 0 0\n13 GET_DRIVER_INFO 1 0 13 3 700\n\
         14 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    for x in 5..25 {
        b.set(x, 15, 2, block(ROAD | 0x08));
    }
    let mut w = world(&b, south(8, 12));
    w.traffic.clear();
    w.load_section(section);
    assert!(w.start_mission());
    w.drain_log();
    let script_car = |w: &World| w.traffic.live().find(|c| c.mission).cloned();
    let mut ticks = 0;
    while !log_has(&mut w, "mission: car 1 driving") {
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(ticks < 400, "DUMMYON never ran");
    }
    let c = script_car(&w).expect("the script's car");
    assert!(!c.abandoned && c.driver, "it has a driver");
    assert_eq!(c.face, 64, "east, the only way its road runs");
    assert!(c.mission, "still the mission's");
    let x0 = c.x;
    run(&mut w, Buttons::NONE, 60);
    assert_eq!(w.score.score, 700, "GET_DRIVER_INFO found the driver");
    let c = script_car(&w).expect("the script's car");
    assert!(c.x > x0, "it drove off east");
    assert_eq!(w.traffic.standing().count(), 0);
}

#[test]
fn car_on_parks_the_car_with_its_driver_in_it_until_dummyon_drives_it_off() {
    // [103]'s `5500 CAR_ON 1280`, whose driver `5516 GET_DRIVER_INFO 1280`
    // binds with no DUMMYON first. In DOSBox-X the car stood 21 s without
    // moving, its driver found, then DUMMYON drove it off
    // (docs/M6B_PROBES.md, CAR_ON).
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         1 (12,15,4) FUTURECAR 0 0\n2 1 (8,12,4) PLAYER 1 256\n\
         3 (8,12,4) DUMMY 0 0\n-1\n\
         10 CAR_ON 1 0 0 0 0\n11 SURVIVE 0 0 0 100 0\n\
         12 GET_DRIVER_INFO 1 0 12 3 700\n13 SURVIVE 0 0 0 20 0\n\
         14 DUMMYON 1 0 0 0 0\n15 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    for x in 5..25 {
        b.set(x, 15, 2, block(ROAD | 0x08));
    }
    let mut w = world(&b, south(8, 12));
    w.traffic.clear();
    w.load_section(section);
    assert!(w.start_mission());
    w.drain_log();
    let script_car = |w: &World| w.traffic.live().find(|c| c.mission).cloned();
    let mut ticks = 0;
    while !log_has(&mut w, "mission: car 1 parked, its driver in it") {
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(ticks < 100, "CAR_ON never ran");
    }
    let c = script_car(&w).expect("the script's car");
    let at = (c.x, c.y);
    assert!(c.driver, "its driver in it");
    assert!(w.traffic.has_driver(c.serial));
    // GET_DRIVER_INFO finds him before any DUMMYON; the car has not moved.
    while w.score.score < 700 {
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(ticks < 600, "GET_DRIVER_INFO found no driver");
    }
    let c = script_car(&w).expect("the script's car");
    assert_eq!((c.x, c.y), at, "it stands where it was made");
    while !log_has(&mut w, "mission: car 1 driving") {
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(ticks < 900, "DUMMYON never ran");
    }
    run(&mut w, Buttons::NONE, 60);
    let c = script_car(&w).expect("the script's car");
    assert!(c.x > at.0, "DUMMYON drove it off east");
}

#[test]
fn sendto_drives_the_car_to_its_trigger_which_fires_and_it_stops_there() {
    // [2]'s `9511 PARKED_ON 277`, `9512 ENABLE 282`, `9527 DUMMYON 277`,
    // `9530 SENDTO 277 -1 -1 282`, as sendto_swap.probe's `sendto_parked`
    // set staged it: D, the destination, on the car's road, and S2 further
    // on with no turning between. In DOSBox-X the car stops at D and stays
    // there; S2 never fires (docs/M6B_PROBES.md, SENDTO).
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         1 (12,15,4) FUTURECAR 0 256\n2 1 (8,12,4) PLAYER 1 256\n\
         3 (24,15,3) DUM_MISSION_TRIG 50 1 1\n4 (34,15,3) DUM_MISSION_TRIG 60 1 1\n-1\n\
         10 PARKED_ON 1 0 0 0 0\n11 ENABLE 3 0 0 0 0\n12 ENABLE 4 0 0 0 0\n\
         13 DUMMYON 1 0 0 0 0\n14 SENDTO 1 0 0 3 10\n15 DONOWT 0 0 0 0 0\n\
         50 DISABLE 3 0 0 0 0\n51 ARROW_OFF 0 -1 0 0 1000\n\
         60 DISABLE 4 0 0 0 0\n61 ARROW_OFF 0 -1 0 0 10000\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..45, 5..25);
    for x in 5..45 {
        b.set(x, 15, 2, block(ROAD | 0x08));
    }
    let mut w = world(&b, south(8, 12));
    w.traffic.clear();
    w.load_section(section);
    assert!(w.start_mission());
    w.drain_log();
    let script_car = |w: &World| w.traffic.live().find(|c| c.mission).cloned();
    let mut ticks = 0;
    while w.score.score < 1010 {
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(
            ticks < 1500,
            "the car never reached D: score {}",
            w.score.score
        );
    }
    let c = script_car(&w).expect("the script's car");
    let at = (c.x, c.y);
    let (bx, by) = c.block();
    assert!((bx - 24).abs() <= 1 && by == 15, "at D: ({bx},{by})");
    run(&mut w, Buttons::NONE, 300);
    assert_eq!(w.score.score, 1010, "S2 never fires");
    let c = script_car(&w).expect("still there");
    assert_eq!((c.x, c.y), at, "it stopped and stays");
    assert!(
        c.driver && c.mission,
        "its driver in it, still the mission's"
    );
}

#[test]
fn an_enabled_moving_trig_hired_fires_as_its_car_passes_him_and_the_car_drives_on() {
    // moving_trig_hired.probe's `mth_reach` staging: car 1 sent off as
    // traffic by `DUMMYON`, passing him on a road two blocks away, and a
    // `MOVING_TRIG_HIRED` on it `ENABLE`d, its own place far off. In
    // DOSBox-X it fired as the car came within its radius of him, and the
    // car drove on through D and S2: it is not sent to the trigger's place
    // (docs/M6B_PROBES.md, MOVING_TRIG_HIRED).
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         1 (12,15,4) FUTURECAR 0 256\n2 1 (20,13,4) PLAYER 1 256\n\
         3 (24,15,3) DUM_MISSION_TRIG 50 1 1\n4 (34,15,3) DUM_MISSION_TRIG 60 1 1\n\
         5 (40,6,3) MOVING_TRIG_HIRED 1 3\n-1\n\
         10 PARKED_ON 1 0 0 0 0\n11 ENABLE 3 0 0 0 0\n12 ENABLE 4 0 0 0 0\n\
         13 ENABLE 5 0 0 0 0\n14 DUMMYON 1 0 0 0 0\n15 DONOWT 0 0 0 0 0\n\
         50 DISABLE 3 0 0 0 0\n51 ARROW_OFF 0 -1 0 0 1000\n\
         60 DISABLE 4 0 0 0 0\n61 ARROW_OFF 0 -1 0 0 10000\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..45, 5..25);
    for x in 5..45 {
        b.set(x, 15, 2, block(ROAD | 0x08));
    }
    let mut w = world(&b, south(20, 13));
    w.traffic.clear();
    w.load_section(section);
    assert!(w.start_mission());
    w.drain_log();
    let mut fired = false;
    let mut ticks = 0;
    while w.score.score < 11000 {
        run(&mut w, Buttons::NONE, 1);
        fired |= log_has(&mut w, "he comes near car 1");
        ticks += 1;
        assert!(
            ticks < 2000,
            "the car never passed D and S2: score {}",
            w.score.score
        );
    }
    assert!(fired, "the trigger fired as the car passed him");
}

#[test]
fn a_moving_trig_never_enabled_does_nothing_as_its_car_passes_him() {
    // moving_trig.probe's `mt6_stock` staging: a stock-shaped
    // `MOVING_TRIG` on car 1, never `ENABLE`d, as all eight stock ones
    // are. In DOSBox-X the car passed him and every frame matched a run
    // without it (docs/M6B_PROBES.md, MOVING_TRIG).
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         1 (12,15,4) FUTURECAR 0 256\n2 1 (20,13,4) PLAYER 1 256\n\
         3 (24,15,3) DUM_MISSION_TRIG 50 1 1\n4 (34,15,3) DUM_MISSION_TRIG 60 1 1\n\
         5 (0,0,0) MOVING_TRIG 1 3 4\n-1\n\
         10 PARKED_ON 1 0 0 0 0\n11 ENABLE 3 0 0 0 0\n12 ENABLE 4 0 0 0 0\n\
         14 DUMMYON 1 0 0 0 0\n15 DONOWT 0 0 0 0 0\n\
         50 DISABLE 3 0 0 0 0\n51 ARROW_OFF 0 -1 0 0 1000\n\
         60 DISABLE 4 0 0 0 0\n61 ARROW_OFF 0 -1 0 0 10000\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..45, 5..25);
    for x in 5..45 {
        b.set(x, 15, 2, block(ROAD | 0x08));
    }
    let mut w = world(&b, south(20, 13));
    w.traffic.clear();
    w.load_section(section);
    assert!(w.start_mission());
    w.drain_log();
    let mut fired = false;
    let mut ticks = 0;
    while w.score.score < 11000 {
        run(&mut w, Buttons::NONE, 1);
        fired |= log_has(&mut w, "comes near car");
        ticks += 1;
        assert!(
            ticks < 2000,
            "the car never passed D and S2: score {}",
            w.score.score
        );
    }
    assert!(!fired, "a MOVING_TRIG never ENABLEd never fires");
}

#[test]
fn a_service_car_is_kept_on_its_run_and_swept_as_traffic_once_released() {
    // service.rs hands a finished ambulance back to traffic with
    // `set_mission(false)` then `wake`; `wake` must not keep it.
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..120, 5..12);
    let mut w = world(&b, south(10, 8));
    w.traffic.clear();
    let car = w
        .traffic
        .spawn_service_car(&w.cars, 0, 100, 8, 2, 64, 1)
        .expect("room for it");
    let kept = |w: &World| w.traffic.live().any(|c| c.serial == car);
    run(&mut w, Buttons::NONE, 10);
    assert!(kept(&w), "on its run, kept however far away");
    w.traffic.set_service(car, 0);
    w.traffic.set_mission(car, false);
    assert!(w.traffic.wake(car));
    assert!(
        w.traffic.live().any(|c| c.serial == car && !c.mission),
        "wake leaves it ordinary traffic"
    );
    run(&mut w, Buttons::NONE, 10);
    assert!(!kept(&w), "swept off screen like any traffic car");
}

#[test]
fn explode_car_blows_up_the_parked_car_across_a_checkpoint_and_pays_no_wreck_bonus() {
    // [102]'s row of parked cars: `1008 PARKED_ON 148` ... `1055 EXPLODE_CAR
    // 148 0 0 0 0`, then a DESTROY on it, as [203] follows its EXPLODE_CAR.
    // The car goes up as any wreck does; nobody pays the player for it.
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         1 (20,15,4) FUTURECAR 0 512\n2 1 (15,15,4) PLAYER 1 256\n-1\n\
         10 PARKED_ON 1 0 0 0 0\n11 SURVIVE 0 0 0 5 0\n\
         12 EXPLODE_CAR 1 0 0 0 500\n13 DESTROY 1 0 0 0 1000\n\
         14 EXPLODE_CAR 1 0 0 0 0\n15 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let fresh = || {
        let mut w = world(&b, south(15, 15));
        w.load_section(section);
        assert!(w.start_mission());
        w.drain_log();
        w
    };
    let mut w = fresh();
    let mut ticks = 0;
    loop {
        let log: Vec<String> = w.drain_log().into_iter().map(|l| l.text).collect();
        if log.iter().any(|l| l.contains("mission: car 1 exploded")) {
            // Written off and gone up on the tick it runs, as any write-off.
            assert!(log.iter().any(|l| l.contains("blew up")), "{log:?}");
            break;
        }
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(ticks < 200, "EXPLODE_CAR never ran");
    }
    assert_eq!(w.score.score, 500, "p5 only");
    // Saved as a wreck, it is still one, and DESTROY sees it.
    let saved = w.checkpoint().unwrap();
    let mut w = fresh();
    w.restore_checkpoint(&saved).unwrap();
    w.drain_log();
    let wrecks = w.traffic.standing().filter(|c| c.wrecked).count();
    assert_eq!(wrecks, 1, "the script's car is a wreck");
    run(&mut w, Buttons::NONE, 20);
    assert_eq!(w.score.score, 1500, "DESTROY pays; the blast pays nothing");
    // A second EXPLODE_CAR finds a wreck, which takes no more harm.
    let log: Vec<String> = w.drain_log().into_iter().map(|l| l.text).collect();
    assert!(
        log.iter().any(|l| l == "mission: car 1 exploded"),
        "{log:?}"
    );
    assert!(
        !log.iter()
            .any(|l| l.contains("blew up") || l.contains("written off"))
    );
    run(&mut w, Buttons::NONE, 20);
    assert!(!log_has(&mut w, "blew up"), "it goes up once");
    assert_eq!(w.score.score, 1500);
}

#[test]
fn explode_car_blows_up_the_car_he_drives_and_the_blast_wastes_him() {
    // [203]'s car bomb: `17282 SURVIVE 0 0 0 1500 0`, then `17320 EXPLODE_CAR
    // 8000`, with him still at the wheel of car 8000.
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         1 (16,15,4) FUTURECAR 0 512\n2 1 (15,15,4) PLAYER 1 256\n-1\n\
         10 PARKED_ON 1 0 0 0 0\n11 IS_PED_IN_CAR 2 12 11 -1 0\n\
         12 SURVIVE 0 0 0 10 0\n13 EXPLODE_CAR 1 0 0 0 0\n\
         14 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.load_section(section);
    assert!(w.start_mission());
    run(&mut w, Buttons::NONE, 4);
    w.step(press(Buttons::ENTER));
    assert!(matches!(w.doing, Doing::Entering(e) if e.mission));
    let mut ticks = 0;
    while w.doing != Doing::Driving {
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(ticks < 200, "he never got in");
    }
    w.drain_log();
    let mut ticks = 0;
    let log = loop {
        let log: Vec<String> = w.drain_log().into_iter().map(|l| l.text).collect();
        if log.iter().any(|l| l == "mission: car 1 exploded") {
            break log;
        }
        assert_eq!(w.doing, Doing::Driving, "until it goes up");
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(ticks < 200, "EXPLODE_CAR never ran");
    };
    // It goes up on that tick, as a bomb in his car does: he is thrown
    // clear and the blast is his end.
    assert!(log.iter().any(|l| l.contains("blew up")), "{log:?}");
    assert!(log.iter().any(|l| l == "player: wasted"), "{log:?}");
    assert_ne!(w.doing, Doing::Driving, "the car is gone from under him");
    assert!(w.driven.is_none());
    assert_eq!(
        w.traffic.standing().filter(|c| c.wrecked).count(),
        1,
        "it stays as a wreck"
    );
    assert_eq!(w.score.score, 0);
}

#[test]
fn a_carbomb_trig_moves_the_job_on_as_the_bomb_shop_fits_his_stolen_car() {
    // [102]'s `1430 ENABLE 3350` on `3350 (0,0,0) CARBOMB_TRIG 162 1445`:
    // he steals car 162 and takes it to a bomb shop. Its line runs as the
    // shop fits the bomb, while he still sits in the car (the owner,
    // 2026-12-11), and its own DISABLE leaves it off. Here the car stands
    // in the shop, so the bomb goes in as he gets in.
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         1 (16,15,4) FUTURECAR 0 512\n2 1 (15,15,4) PLAYER 1 256\n\
         3 (0,0,0) CARBOMB_TRIG 1 50\n4 1 (16,15,4) BOMBSHOP 0 0\n-1\n\
         10 PARKED_ON 1 0 0 0 0\n11 ENABLE 3 0 0 0 0\n12 DONOWT 0 0 0 0 0\n\
         50 DISABLE 3 0 0 0 0\n51 ARROW_OFF 0 -1 0 0 1000\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.traffic.clear();
    w.load_section(section);
    assert!(w.start_mission());
    w.score.score = 5_000;
    run(&mut w, Buttons::NONE, 4);
    assert!(!log_has(&mut w, "starts line 50"), "not before the bomb");
    w.step(press(Buttons::ENTER));
    let mut ticks = 0;
    while w.score.score != 1_000 {
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(
            ticks < 300,
            "the job never moved on: score {}",
            w.score.score
        );
    }
    assert_eq!(w.doing, Doing::Driving, "he is still at the wheel");
    assert_eq!(w.bombs.iter().filter(|b| b.kind != 0).count(), 1);
    // Spent: sitting on in the bombed car pays nothing more.
    run(&mut w, Buttons::NONE, 50);
    assert_eq!(w.score.score, 1_000);
}

#[test]
fn a_correct_mod_trig_starts_its_line_as_he_gets_into_its_model_in_its_square() {
    // correct_mod_trig.probe's first half: two `CORRECT_MOD_TRIG`s, never
    // `ENABLE`d, on the square of a parked saloon (model 0). The saloon's
    // starts its line as he takes the wheel; the bus's (model 1) is
    // latched, firing without a line, and stays so as he drives off
    // (DOSBox-X, docs/M6B_PROBES.md, CORRECT_MOD_TRIG).
    use ppc_sim::mission::vm::TriggerState;

    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         1 1 (16,15,4) PARKED 0 512\n2 1 (15,15,4) PLAYER 1 256\n\
         3 (16,15,4) CORRECT_MOD_TRIG 50 1 0\n4 (16,15,4) CORRECT_MOD_TRIG 60 1 1\n-1\n\
         10 DONOWT 0 0 0 0 0\n\
         50 DISABLE 3 0 0 0 0\n51 ARROW_OFF 0 -1 0 0 1000\n\
         60 DISABLE 4 0 0 0 0\n61 ARROW_OFF 0 -1 0 0 10000\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.traffic.clear();
    w.load_section(section);
    assert!(w.start_mission());
    run(&mut w, Buttons::NONE, 4);
    assert_eq!(w.score.score, 0, "on foot beside the car: nothing");
    w.step(press(Buttons::ENTER));
    let mut ticks = 0;
    while w.score.score != 1_000 {
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(ticks < 300, "the line never ran: score {}", w.score.score);
    }
    assert_eq!(w.doing, Doing::Driving);
    let state = |w: &World, t: usize| w.mission.as_ref().unwrap().triggers[t].state;
    assert_eq!(state(&w, 0), TriggerState::Disabled);
    assert_eq!(state(&w, 1), TriggerState::Firing, "the bus's is latched");
    run(&mut w, Buttons::UP, 60);
    assert_eq!(state(&w, 1), TriggerState::Firing);
    assert_eq!(w.score.score, 1_000);
}

#[test]
fn a_carstuck_trig_fires_for_a_car_standing_off_the_road_and_not_on_it() {
    // [202]'s `23610 (0,0,0) CARSTUCK_TRIG 280 175`, twice: car 1 stands
    // on grass, car 2 on a road with arrows, both in his view and both
    // ENABLEd. Only the one off the road counts its 65 frames and pays
    // (DOSBox-X, docs/M6B_PROBES.md, CARSTUCK_TRIG).
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         1 (13,15,4) FUTURECAR 0 512\n2 (17,15,4) FUTURECAR 0 512\n\
         3 1 (15,15,4) PLAYER 1 256\n\
         4 (0,0,0) CARSTUCK_TRIG 50 1\n5 (0,0,0) CARSTUCK_TRIG 60 2\n-1\n\
         10 PARKED_ON 1 0 0 0 0\n11 PARKED_ON 2 0 0 0 0\n\
         12 ENABLE 4 0 0 0 0\n13 ENABLE 5 0 0 0 0\n14 DONOWT 0 0 0 0 0\n\
         50 DISABLE 4 0 0 0 0\n51 ARROW_OFF 0 -1 0 0 1000\n\
         60 DISABLE 5 0 0 0 0\n61 ARROW_OFF 0 -1 0 0 10000\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    // A road running north (its arrows) down column 17; grass at (13,15).
    for y in 5..25 {
        b.set(17, y, 2, block(ROAD | 0x01));
    }
    b.set(13, 15, 2, block(FIELD));
    let mut w = world(&b, south(15, 15));
    w.traffic.clear();
    w.load_section(section);
    assert!(w.start_mission());
    run(&mut w, Buttons::NONE, 30);
    assert!(!log_has(&mut w, "starts line 50"), "not before 65 frames");
    let mut ticks = 30;
    while w.score.score == 0 {
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(ticks < 400, "the car on the grass never counted");
    }
    assert_eq!(w.score.score, 1_000);
    // The car on the road never counts.
    run(&mut w, Buttons::NONE, 400);
    assert_eq!(w.score.score, 1_000);
}

#[test]
fn a_dum_ped_block_trig_fires_as_its_man_walks_onto_its_square_enabled_or_not() {
    // dum_ped_block_trig.probe on a street: two men walk 12 blocks west,
    // each through a `DUM_PED_BLOCK_TRIG` of radius 2. U (on man 30) is
    // never `ENABLE`d, E (on 31) is; both start their lines as the man's
    // block comes two blocks from theirs, and not before (DOSBox-X,
    // docs/M6B_PROBES.md, DUM_PED_BLOCK_TRIG).
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         3 1 (15,15,4) PLAYER 1 256\n\
         30 (1312,544,256) FUTUREPED 0 0\n31 (1312,1440,256) FUTUREPED 0 0\n\
         50 (8,8,4) DUMMY 0 0\n51 (8,22,4) DUMMY 0 0\n\
         40 (14,8,4) DUM_PED_BLOCK_TRIG 300 2 30\n\
         41 (14,22,4) DUM_PED_BLOCK_TRIG 400 2 31\n-1\n\
         10 PED_ON 30 0 0 0 0\n11 PED_ON 31 0 0 0 0\n12 ENABLE 41 0 0 0 0\n\
         13 SET_PED_SPEED 30 0 0 2 0\n14 SET_PED_SPEED 31 0 0 2 0\n\
         15 PED_SENDTO 50 0 0 30 0\n16 PED_SENDTO 51 0 0 31 0\n17 DONOWT 0 0 0 0 0\n\
         300 DISABLE 40 0 0 0 0\n301 ARROW_OFF 0 -1 0 0 1000\n\
         400 DISABLE 41 0 0 0 0\n401 ARROW_OFF 0 -1 0 0 10000\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.traffic.clear();
    w.peds.clear();
    w.load_section(section);
    assert!(w.start_mission());
    run(&mut w, Buttons::NONE, 10);
    let slot = |w: &World, label: i32| {
        let vm = w.mission.as_ref().unwrap();
        let d = vm.decls.iter().find(|d| d.label == label).unwrap();
        usize::try_from(d.handle).unwrap()
    };
    let (p1, p2) = (slot(&w, 30), slot(&w, 31));
    let block_x = |w: &World, s: usize| w.peds.p[s].x >> 21;
    assert_eq!(block_x(&w, p1), 20);
    let mut ticks = 0;
    while w.score.score != 11_000 {
        let (x1, x2) = (block_x(&w, p1), block_x(&w, p2));
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(ticks < 2_000, "never fired: score {}", w.score.score);
        // Not paid while a man's block was still three or more off.
        if x1 > 16 {
            assert_eq!(w.score.score % 10_000, 0, "U fired from block {x1}");
        }
        if x2 > 16 {
            assert!(w.score.score < 10_000, "E fired from block {x2}");
        }
    }
    assert!(block_x(&w, p1) >= 15 && block_x(&w, p2) >= 15);
    // Each line disabled its own: walking on, nothing more.
    run(&mut w, Buttons::NONE, 300);
    assert_eq!(w.score.score, 11_000);
}

#[test]
fn expl_ped_uses_the_current_position_and_can_target_a_body_twice() {
    use ppc_sim::mission::Vm;
    use ppc_sim::peds::Killer;

    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        85 1 (15,15,4) PLAYER 1 256\n20 (1088,1088,256) FUTUREPED 0 0\n\
        21 (1216,1216,256) FUTUREPED 0 0\n-1\n\
        10 PED_ON 20 0 19 147 0\n11 PED_ON 21 0 19 148 0\n\
        12 EXPL_PED 20 14 19 0 10\n14 EXPL_PED 20 15 19 0 20\n\
        15 EXPL_PED 999 16 19 0 40\n16 DONOWT 0 0 0 0 0\n19 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.peds.clear();
    let mut vm = Vm::new(section);
    vm.run_frame(&mut w);
    vm.run_frame(&mut w);
    let a = vm.decls[1].handle as usize;
    let b = vm.decls[2].handle as usize;
    let bystander = &w.peds.p[b];
    let point = (bystander.x + (1 << 16), bystander.y, bystander.layer);
    (w.peds.p[a].x, w.peds.p[a].y, w.peds.p[a].layer) = point;
    vm.run_frame(&mut w);
    let blast = &w.weapons.blasts[0];
    assert_eq!((blast.x, blast.y, blast.layer), point);
    for slot in [a, b] {
        assert_eq!(
            w.peds.killers.get(&w.peds.p[slot].serial),
            Some(&Killer::Player)
        );
    }
    assert_eq!(w.score.score, 910);
    for _ in 0..3 {
        vm.run_frame(&mut w);
    }
    assert_eq!(vm.running()[0].1, 16);
    assert_eq!(w.score.score, 970);
    assert_eq!(w.weapons.stats.blasts, 2);
}

#[test]
fn expl_ped_targets_the_player_on_foot_and_spares_him_at_the_wheel() {
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        1 (16,15,4) FUTURECAR 0 512\n2 1 (15,15,4) PLAYER 1 256\n-1\n\
        10 PARKED_ON 1 0 0 0 0\n11 IS_PED_IN_CAR 2 12 11 -1 0\n\
        12 EXPL_PED 2 13 11 0 10\n13 IS_GOAL_DEAD 1 14 14 0 200\n14 DONOWT 0 0 0 0 0\n-1\n";
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    for driving in [false, true] {
        let script = if driving {
            text.to_owned()
        } else {
            text.replace("IS_PED_IN_CAR 2 12 11 -1 0", "ARROW_OFF 0 12 0 0 0")
                .replace("PARKED_ON 1", "ARROW_OFF 0")
        };
        let section = &ppc_formats::mission::parse(script.as_bytes()).unwrap()[0];
        let mut w = world(&b, south(15, 15));
        w.load_section(section);
        assert!(w.start_mission());
        if driving {
            run(&mut w, Buttons::NONE, 4);
            w.step(press(Buttons::ENTER));
        }
        run(&mut w, Buttons::NONE, 100);
        assert_eq!(w.score.score, if driving { 210 } else { 10 });
        if driving {
            assert_eq!(w.doing, Doing::Driving);
            assert_eq!(w.weapons.stats.blasts, 0);
        } else {
            assert!(log_has(&mut w, "player: wasted"));
            assert_eq!(w.weapons.stats.blasts, 1);
        }
    }
}

#[test]
fn expl_ped_on_a_seated_driver_marks_only_the_car_across_a_checkpoint() {
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        1 (16,15,4) FUTURECAR 0 512\n20 (0,0,0) DUMMY 0 0\n-1\n\
        10 CAR_ON 1 0 0 0 0\n11 GET_DRIVER_INFO 1 12 19 20 0\n\
        12 EXPL_PED 20 13 19 0 10\n13 IS_GOAL_DEAD 20 19 14 0 100\n\
        14 DESTROY 1 15 19 10 1000\n15 GET_DRIVER_INFO 1 19 19 20 10000\n\
        19 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.load_section(section);
    assert!(w.start_mission());
    for _ in 0..20 {
        if w.score.score == 10 {
            break;
        }
        w.step(press(Buttons::NONE));
    }
    assert_eq!(w.score.score, 10);
    let saved = w.checkpoint().unwrap();
    let mut restored = world(&b, south(15, 15));
    restored.restore_checkpoint(&saved).unwrap();
    assert_eq!(restored.hash(), w.hash());
    run(&mut restored, Buttons::NONE, 20);
    assert_eq!(restored.score.score, 11010);
    assert_eq!(restored.weapons.stats.blasts, 0);
}

#[test]
fn destroy_pays_once_the_spawned_pedestrian_is_killed() {
    use ppc_sim::mission::Vm;

    // NYC's `2540 DESTROY 227 0 -1 0 10000`, on a fresh ped.
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        227 1 (8224,9056,256) FUTUREPED 0 0\n-1\n\
        2530 PED_ON 227 0 -1 140 0\n2540 DESTROY 227 0 -1 0 10000\n\
        2550 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let b = CmpBuilder::new(1);
    let mut w = world(&b, south(128, 141));
    let mut vm = Vm::new(section);
    for _ in 0..5 {
        vm.run_frame(&mut w);
    }
    assert_eq!(vm.running()[0].1, 2540, "he lives");
    assert_eq!(w.score.score, 0);
    let slot = vm.decls[0].handle as usize;
    assert!(w.peds.p[slot].alive);
    w.peds.kill(slot, None);
    vm.run_frame(&mut w);
    assert_eq!(vm.running()[0].1, 2550);
    assert_eq!(w.score.score, 10000);
}

#[test]
fn is_goal_dead_pays_when_his_bullet_kills_the_made_ped_across_a_checkpoint() {
    use ppc_sim::mission::Vm;
    use ppc_sim::peds::Killer;

    // MIAMI's [102] 23672: made ped 11800 must die by the PLAYER, 85.
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        85 1 (6,9,1) PLAYER 84 256\n11800 1 (8224,9056,256) FUTUREPED 0 512\n-1\n\
        0 PED_ON 11800 0 0 0 0\n23672 IS_GOAL_DEAD 11800 0 23672 85 100\n\
        2 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    for by_bullet in [true, false] {
        let mut w = world(&b, south(15, 15));
        w.peds.clear();
        let mut vm = Vm::new(section);
        vm.run_frame(&mut w);
        // He stands where the blood test's ped does: 24 px south of him.
        let slot = vm.decls[1].handle as usize;
        let serial = w.peds.p[slot].serial;
        let p = &mut w.peds.p[slot];
        p.x = i64::from(w.player.x);
        p.y = i64::from(w.player.y) + (24 << 16);
        p.layer = w.player.layer;
        if by_bullet {
            w.arms.give(ppc_sim::weapons::weapon::PISTOL, 10);
            for _ in 0..20 {
                w.step(press(Buttons::FIRE));
                if w.peds.p[slot].shot != 0 {
                    break;
                }
            }
            assert_ne!(w.peds.p[slot].shot, 0, "the bullet should hit him");
            assert_eq!(w.peds.killers.get(&serial), Some(&Killer::Player));
        } else {
            // A train's doing: nobody's.
            w.peds.kill(slot, None);
            assert!(w.peds.killers.is_empty());
        }
        let score = w.score.score;
        w.mission = Some(Box::new(vm));
        let mut restored = world(&b, south(15, 15));
        restored
            .restore_checkpoint(&w.checkpoint().unwrap())
            .unwrap();
        assert_eq!(w.hash(), restored.hash());
        assert_eq!(restored.peds.killers, w.peds.killers);
        for w in [&mut w, &mut restored] {
            let mut vm = w.mission.take().unwrap();
            vm.run_frame(w);
            vm.run_frame(w);
            if by_bullet {
                assert_eq!(vm.running()[0].1, 2);
                assert_eq!(w.score.score, score + 100);
            } else {
                assert_eq!(vm.running()[0].1, 23672, "dead, but not by him");
                assert_eq!(w.score.score, score);
            }
        }
    }
}

#[test]
fn destroy_of_a_seated_driver_waits_for_his_car_to_go() {
    // A driver bound by GET_DRIVER_INFO has no pedestrian slot while he
    // sits: he dies with his car, written off or gone.
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        277 1 (12,10,3) PARKED 1 0\n395 (0,0,0) DUMMY 0 0\n-1\n\
        9584 GET_DRIVER_INFO 277 0 0 395 0\n\
        9585 DESTROY 395 0 0 0 5000\n9590 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let b = CmpBuilder::new(1);
    for removed in [false, true] {
        let mut w = world(&b, south(12, 10));
        w.load_section(section);
        assert!(w.start_mission());
        let mut vm = w.mission.take().unwrap();
        let car = vm.cars[0];
        assert!(w.traffic.set_driver(car, true));
        for _ in 0..4 {
            vm.run_frame(&mut w);
        }
        assert_eq!(vm.running()[0].1, 9585, "his car is whole");
        assert_eq!(w.score.score, 0);
        if removed {
            assert!(w.traffic.remove_car(car));
        } else {
            w.traffic.car_mut(car).unwrap().wrecked = true;
        }
        vm.run_frame(&mut w);
        assert_eq!(vm.running()[0].1, 9590, "removed: {removed}");
        assert_eq!(w.score.score, 5000);
    }
}

#[test]
fn get_car_info_keeps_the_last_vehicle_and_its_borrowed_binding_across_a_checkpoint() {
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        1 1 (21,15,4) PARKED 0 512\n2 1 (16,15,4) PARKED 0 512\n\
        3 1 (15,15,4) PLAYER 1 256\n4 (0,0,0) DUMMY 0 0\n5 (0,0,0) DUMMY 0 0\n-1\n\
        10 IS_PED_IN_CAR 3 11 10 -1 0\n11 GET_CAR_INFO 3 12 90 4 1\n\
        12 IS_PED_IN_CAR 3 12 13 -1 0\n13 GET_CAR_INFO 3 14 90 5 2\n\
        14 RESET 0 90 0 0 0\n90 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let fresh = || world(&b, south(15, 15));
    let mut w = fresh();
    w.load_section(section);
    assert!(w.start_mission());
    w.step(press(Buttons::ENTER));
    run(&mut w, Buttons::NONE, 180);
    assert_eq!(w.doing, Doing::Driving);
    assert_eq!(w.score.score, 1);
    w.step(press(Buttons::ENTER));
    // Save on foot just before the script reads the last car a second time.
    for _ in 0..180 {
        if w.mission.as_ref().unwrap().running()[0].1 == 13 {
            break;
        }
        run(&mut w, Buttons::NONE, 1);
    }
    assert_eq!(w.mission.as_ref().unwrap().running()[0].1, 13);
    let mut restored = fresh();
    restored
        .restore_checkpoint(&w.checkpoint().unwrap())
        .unwrap();
    for w in [&mut w, &mut restored] {
        let mut vm = w.mission.take().unwrap();
        vm.run_frame(w);
        assert_eq!(vm.running()[0].1, 14);
        assert_eq!(w.score.score, 3);
        assert_eq!(vm.decls[3].handle, 1);
        assert_eq!(vm.decls[4].handle, 1);
        let car = vm.cars[1];
        vm.run_frame(w);
        assert!(w.traffic.car_mut(car).unwrap().mission);
        assert_eq!(vm.decls[3].handle, -1);
        assert_eq!(vm.decls[4].handle, -1);
        w.mission = Some(vm);
    }
    assert_eq!(w.hash(), restored.hash());
}

#[test]
fn get_driver_info_keeps_the_seated_driver_across_a_checkpoint() {
    use ppc_sim::mission::{DeclKind, vm::Follows};

    // Stock command 9584, followed by supported observers of the named driver.
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        277 1 (12,10,3) PARKED 1 0\n395 (0,0,0) DUMMY 0 0\n-1\n\
        9584 GET_DRIVER_INFO 277 0 0 395 0\n\
        9585 IS_PED_IN_CAR 395 9586 9590 1 37\n\
        9586 ARROWPED 395 9590 -1 0 0\n9590 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let b = CmpBuilder::new(1);
    let fresh = || world(&b, south(12, 10));
    let mut w = fresh();
    w.load_section(section);
    assert!(w.start_mission());
    let mut vm = w.mission.take().unwrap();
    let car = vm.cars[0];
    assert!(w.traffic.set_driver(car, true));
    vm.run_frame(&mut w);
    assert_eq!(vm.decls[1].kind, Some(DeclKind::Ped));
    assert_eq!(vm.decls[1].handle, -1);
    assert!(w.traffic.has_driver(car));
    assert!(w.peds.p.iter().all(|p| !p.alive));
    w.mission = Some(vm);
    let mut restored = fresh();
    restored
        .restore_checkpoint(&w.checkpoint().unwrap())
        .unwrap();
    assert_eq!(w.hash(), restored.hash());
    for w in [&mut w, &mut restored] {
        let mut vm = w.mission.take().unwrap();
        vm.run_frame(w);
        assert_eq!(vm.running()[0].1, 9586);
        assert_eq!(w.score.score, 37);
        vm.run_frame(w);
        let arrow = vm.arrow.unwrap();
        assert_eq!(arrow.follows, Follows::Driver(car));
        let (x, y, ..) = w.traffic.find_car(car).unwrap();
        assert_eq!(arrow.target[..2], [(x << 1) as i32, (y << 1) as i32]);
        assert!(w.traffic.remove_car(car));
        vm.run_frame(w);
        assert!(vm.arrow.unwrap().at.is_none());
    }
}

#[test]
fn ped_out_of_car_rebinds_both_names_and_the_stock_arrow_after_a_retry() {
    use ppc_sim::mission::vm::Follows;

    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        277 1 (12,10,3) PARKED 1 0\n395 (0,0,0) DUMMY 0 0\n396 (0,0,0) DUMMY 0 0\n-1\n\
        9582 GET_DRIVER_INFO 277 0 0 396 0\n9583 ARROWPED 396 0 0 0 0\n\
        9584 GET_DRIVER_INFO 277 0 0 395 0\n9585 PED_OUT_OF_CAR 277 0 0 0 0\n\
        9586 ARROWPED 395 0 0 0 0\n9587 PED_OUT_OF_CAR 396 0 -1 0 17\n\
        9588 PED_OUT_OF_CAR 277 -1 9590 0 32\n9590 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let b = CmpBuilder::new(1);
    let mut w = world(&b, south(12, 10));
    w.load_section(section);
    assert!(w.start_mission());
    let mut vm = w.mission.take().unwrap();
    let car = vm.cars[0];
    assert!(w.traffic.set_driver(car, true));
    for _ in 0..3 {
        vm.run_frame(&mut w);
    }
    let mut last = None;
    while let Some(serial) = w.peds.spawn_mission(0, 0, 0, 0) {
        last = Some(serial);
    }
    let c = w.traffic.car_mut(car).unwrap();
    c.speed = 123;
    c.mdest_on = true;
    c.want_route = true;
    vm.run_frame(&mut w);
    assert_eq!(vm.running()[0].1, 9585);
    let c = w.traffic.car_mut(car).unwrap();
    assert!(c.driver && c.mdest_on && c.want_route);
    assert_eq!(c.speed, 123);
    // Car 277 has turn 0 (south, face 128); left-hand door exits east (+X, 64).
    let expected = (c.x + (14 << 16), c.y, c.layer, 64);
    w.mission = Some(vm);
    let mut restored = world(&b, south(12, 10));
    restored
        .restore_checkpoint(&w.checkpoint().unwrap())
        .unwrap();
    for w in [&mut w, &mut restored] {
        let mut vm = w.mission.take().unwrap();
        assert!(w.peds.take_mission(last.unwrap()));
        vm.run_frame(w);
        let slot = usize::try_from(vm.decls[1].handle).unwrap();
        assert_eq!(vm.decls[2].handle, slot as i32);
        assert_eq!(vm.arrow.unwrap().follows, Follows::Ped(slot));
        let c = w.traffic.car_mut(car).unwrap();
        assert!(c.abandoned && !c.driver && !c.mdest_on && !c.want_route);
        assert_eq!(c.speed, 0);
        let p = &mut w.peds.p[slot];
        assert_eq!((p.x, p.y, p.layer, p.angle), expected);
        p.y += 20 << 16;
        let xy = [(p.x << 1) as i32, (p.y << 1) as i32];
        for next in [9587, 9588, 9590] {
            vm.run_frame(w);
            assert_eq!(vm.running()[0].1, next);
            assert_eq!(vm.arrow.unwrap().target[..2], xy);
        }
        assert_eq!(w.score.score, 17);
        w.mission = Some(vm);
    }
    assert_eq!(w.hash(), restored.hash());
}

#[test]
fn ped_out_of_car_accepts_the_driver_name_and_waits_on_an_unbound_name() {
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        277 1 (12,10,3) PARKED 1 0\n395 (0,0,0) DUMMY 0 0\n-1\n\
        10 GET_DRIVER_INFO 277 20 -1 395 0\n20 PED_OUT_OF_CAR 395 30 -1 0 7\n\
        30 PED_OUT_OF_CAR 999 -1 -1 0 13\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    for remove_car in [false, true] {
        let mut w = world(&CmpBuilder::new(1), south(12, 10));
        w.load_section(section);
        assert!(w.start_mission());
        let mut vm = w.mission.take().unwrap();
        let car = vm.cars[0];
        assert!(w.traffic.set_driver(car, true));
        vm.run_frame(&mut w);
        if remove_car {
            assert!(w.traffic.remove_car(car));
        }
        vm.run_frame(&mut w);
        assert_eq!(vm.decls[1].handle >= 0, !remove_car);
        vm.run_frame(&mut w);
        assert_eq!(vm.running()[0].1, 30);
        assert_eq!(w.score.score, 7);
    }
}

#[test]
fn get_driver_info_pays_only_for_a_live_driver_and_valid_destination() {
    use ppc_sim::mission::vm::Follows;

    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        277 1 (12,10,3) PARKED 1 0\n278 1 (13,10,3) PARKED 0 0\n\
        395 (0,0,0) DUMMY 0 0\n-1\n\
        10 GET_DRIVER_INFO 277 20 90 395 11\n\
        20 GET_DRIVER_INFO 278 90 30 395 12\n\
        30 GET_DRIVER_INFO 278 90 40 395 13\n\
        40 GET_DRIVER_INFO 277 90 50 999 14\n\
        50 GET_DRIVER_INFO 999 90 60 395 15\n\
        60 ARROWPED 395 90 -1 0 0\n90 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut w = world(&CmpBuilder::new(1), south(12, 10));
    w.load_section(section);
    assert!(w.start_mission());
    let mut vm = w.mission.take().unwrap();
    let (occupied, empty) = (vm.cars[0], vm.cars[1]);
    assert!(w.traffic.set_driver(occupied, true));
    for next in [20, 30, 40, 50, 60, 90] {
        if next == 40 {
            assert!(w.traffic.remove_car(empty));
        }
        vm.run_frame(&mut w);
        assert_eq!(vm.running()[0].1, next);
        assert_eq!(w.score.score, 11);
    }
    assert_eq!(vm.arrow.unwrap().follows, Follows::Driver(occupied));
}

#[test]
fn london_drive_by_uses_both_windows_and_expires_after_reload() {
    use ppc_sim::input::TwinStick;
    use ppc_sim::weapons::weapon;

    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n-1\n\
        0 PLAYER_DRIVE_BY 0 0 0 0 0\n1 SURVIVE 0 0 0 50 0\n\
        2 PLAYER_DRIVE_BY_OFF 0 0 0 0 7\n3 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let fresh = || {
        let mut w = world(&b, south(15, 15));
        w.cars[0].doors[0].rpx = -24;
        w.put_in_car(0, 15, 15, 128);
        w.load_section(section);
        assert!(w.start_mission());
        w.arms.give(weapon::PISTOL, 3);
        w
    };
    let mut w = fresh();
    assert!(!w.can_drive_by());
    run(&mut w, Buttons::NONE, 4);
    assert!(w.can_drive_by());
    let active = w.checkpoint().unwrap();
    // Facing south, the right window is west. Independent aim overrides steering.
    for (key, aim, heading) in [
        (Buttons::NONE, None, 192),
        (Buttons::LEFT, None, 64),
        (Buttons::RIGHT, Some(40), 64),
        (Buttons::LEFT, Some(220), 192),
    ] {
        let mut restored = fresh();
        restored.restore_checkpoint(&active).unwrap();
        assert_eq!(restored.hash(), w.hash());
        let mut input = press(Buttons::FIRE.with(key, true));
        input.twin_stick = aim.map(|angle| TwinStick {
            aim_angle: Some(angle),
            ..Default::default()
        });
        restored.step(input);
        restored.step(input);
        let shot = restored.weapons.shots.iter().find(|s| s.alive).unwrap();
        assert_eq!(shot.heading, heading);
        let car = &restored.driven.as_ref().unwrap().veh;
        assert_eq!(shot.x > car.ox, heading == 64);
        assert_eq!(restored.arms.ammo[weapon::PISTOL], 2);
        run(&mut restored, Buttons::NONE, 120);
        assert_eq!(restored.score.score, 7);
        assert!(!restored.can_drive_by());
        run(&mut restored, Buttons::FIRE, 30);
        assert_eq!(restored.weapons.stats.fired, 1);
        assert_eq!(restored.arms.ammo[weapon::PISTOL], 2);
    }
    w.arms.give(weapon::ROCKET, 1);
    run(&mut w, Buttons::FIRE, 4);
    assert_eq!(w.weapons.stats.fired, 0);
    assert_eq!(w.arms.ammo[weapon::ROCKET], 1);
    w.arms.give(weapon::MACHINE_GUN, 2);
    for _ in 0..80 {
        w.step(press(Buttons::FIRE));
        if w.weapons.stats.fired == 5 {
            break;
        }
    }
    assert_eq!(w.weapons.stats.fired, 5);
    assert_eq!(w.arms.ammo[weapon::MACHINE_GUN], 1);
}

#[test]
fn freeze_timed_preserves_car_controls_across_a_checkpoint() {
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n-1\n0 FREEZE_TIMED 130 -1 0 0 37\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.park(0, -20, 0, 128);
    w.mission = Some(Box::new(ppc_sim::mission::Vm::new(section)));
    run(&mut w, Buttons::NONE, 4);
    assert_eq!(w.score.score, 37);
    let mut restored = world(&b, south(15, 15));
    restored
        .restore_checkpoint(&w.checkpoint().unwrap())
        .unwrap();
    assert_eq!(restored.hash(), w.hash());
    for world in [&mut w, &mut restored] {
        world.step(press(Buttons::ENTER));
        assert!(matches!(world.doing, Doing::Entering(_)));
        run(world, Buttons::NONE, 100);
        assert_eq!(world.doing, Doing::Driving);
        world.step(press(Buttons::ENTER));
        assert!(matches!(world.doing, Doing::Exiting(_)));
    }
    assert_eq!(restored.hash(), w.hash());
}

#[test]
fn freeze_enter_holds_him_in_the_car_across_a_checkpoint_until_unfreeze_enter() {
    // [103]'s trapped cars: `2033 FREEZE_ENTER` after he steals the car,
    // `2301 UNFREEZE_ENTER` where he was told to take it. While frozen the
    // Enter key does nothing; it is dropped, not queued.
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n-1\n\
         0 FREEZE_ENTER 0 0 0 0 0\n1 SURVIVE 0 0 0 100 0\n\
         2 UNFREEZE_ENTER 0 0 0 0 7\n3 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let fresh = || {
        let mut w = world(&b, south(15, 15));
        w.put_in_car(0, 15, 15, 128);
        w.load_section(section);
        assert!(w.start_mission());
        w.drain_log();
        w
    };
    let mut w = fresh();
    run(&mut w, Buttons::NONE, 4);
    assert!(w.enter_frozen);
    w.step(press(Buttons::ENTER));
    assert!(log_has(&mut w, "player: Enter refused"));
    assert_eq!(w.doing, Doing::Driving, "he stays at the wheel");

    let mut restored = fresh();
    restored
        .restore_checkpoint(&w.checkpoint().unwrap())
        .unwrap();
    assert!(restored.enter_frozen);
    assert_eq!(restored.hash(), w.hash());
    let mut w = restored;
    run(&mut w, Buttons::NONE, 20);
    w.step(press(Buttons::ENTER));
    assert_eq!(w.doing, Doing::Driving);

    let mut ticks = 0;
    while w.enter_frozen {
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(ticks < 400, "UNFREEZE_ENTER never ran");
    }
    assert_eq!(w.score.score, 7);
    w.step(press(Buttons::ENTER));
    assert!(matches!(w.doing, Doing::Exiting(_)), "now he gets out");
    let saved = w.checkpoint().unwrap();
    let mut again = fresh();
    again.restore_checkpoint(&saved).unwrap();
    assert!(!again.enter_frozen);
}

#[test]
fn freeze_enter_on_foot_keeps_him_out_of_the_car_beside_him() {
    // AmiGTA1 drops the key whatever he is doing. No stock script freezes
    // him on foot, but a frozen player is not to board a car either.
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n-1\n0 FREEZE_ENTER 0 0 0 0 0\n\
         1 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.park(0, -20, 0, 128);
    w.load_section(section);
    assert!(w.start_mission());
    run(&mut w, Buttons::NONE, 4);
    assert!(w.enter_frozen);
    w.step(press(Buttons::ENTER));
    run(&mut w, Buttons::NONE, 20);
    assert_eq!(w.doing, Doing::OnFoot);
}

#[test]
fn a_script_bomb_stays_the_scripts_across_a_checkpoint() {
    let mut w = setbomb_world("11 SETBOMB 189 -1 -1 2 0\n");
    run(&mut w, Buttons::NONE, 30);
    assert!(w.bombs[0].script && w.bombs[0].kind == 2);
    let saved = w.checkpoint().unwrap();
    let mut restored = setbomb_world("11 SETBOMB 189 -1 -1 2 0\n");
    restored.restore_checkpoint(&saved).unwrap();
    assert_eq!(restored.bombs, w.bombs);
    assert_eq!(restored.hash(), w.hash());
}

#[test]
fn new_guernsey_crane_exports_cars_and_pays_once_for_two_taxis() {
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        270 1 (0,0,0) GTA_DEMAND 0 22 -1 2\n\
        285 1 (864,14114,192) CRANE 1 512\n286 1 (13,218,3) TRIGGER 1 0\n-1\n\
        1509 DO_GTA 270 0 -1 0 20000\n1510 DONOWT 0 0 0 0 0\n\
        1 SURVIVE 0 0 30 30 0\n2 CRANE 285 -1 -1 286 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 9..18, 214..223);
    let fresh = || {
        let mut w = world(&b, south(13, 218));
        w.cars[0].value = [4; 4];
        w.cars.push(CarInfo {
            model: 22,
            ..w.cars[0].clone()
        });
        w.load_section(section);
        w.start_mission();
        w
    };
    let mut w = fresh();
    for (i, (model, expected)) in [(0, 4000), (2, 8000), (2, 30000)].into_iter().enumerate() {
        w.put_in_car(model, 13, 218, 0);
        // put_in_car is a fixture. A street car already has a traffic serial.
        let serial = 1000 + i as u64;
        w.driven.as_mut().unwrap().serial = serial;
        run(&mut w, Buttons::NONE, 600);
        assert!(w.driven.as_ref().is_some_and(|car| car.serial == serial));
        let before = w.score.score;
        w.step(press(Buttons::ENTER));
        for _ in 0..300 {
            w.step(press(Buttons::NONE));
            if w.mission.as_ref().unwrap().cranes[0].cargo().is_some() {
                break;
            }
        }
        assert!(w.mission.as_ref().unwrap().cranes[0].cargo().is_some());
        assert!(w.traffic.find_car(serial).is_none());
        assert_eq!(w.score.score, before);
        if i == 2 {
            let mut restored = fresh();
            restored
                .restore_checkpoint(&w.checkpoint().unwrap())
                .unwrap();
            assert_eq!(restored.hash(), w.hash());
            w = restored;
        }
        run(&mut w, Buttons::NONE, 1600);
        assert_eq!(w.score.score, expected, "export {i}");
    }
    assert_eq!(w.mission.as_ref().unwrap().running()[0].1, 1510);
}

#[test]
fn bank_alarms_survive_a_checkpoint_until_mission_reset() {
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n241 (128,141,3) DUMMY 0 0\n-1\n\
        0 BANK_ALARM_ON 0 0 -1 241 0\n1 RESET 0 -1 -1 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut w = world(&CmpBuilder::new(1), south(128, 141));
    let mut vm = ppc_sim::mission::Vm::new(section);
    vm.run_frame(&mut w);
    w.mission = Some(Box::new(vm));
    let saved = w.checkpoint().unwrap();
    let mut restored = world(&CmpBuilder::new(1), south(128, 141));
    restored.restore_checkpoint(&saved).unwrap();
    assert_eq!(restored.hash(), w.hash());
    let mut vm = restored.mission.take().unwrap();
    assert_eq!(
        vm.bank_alarms,
        [Some([8224, 9056, 192]), None, None, None, None]
    );
    vm.run_frame(&mut restored);
    assert_eq!(vm.bank_alarms, [None; 5]);
}

#[test]
fn legacy_checkpoint_restores_the_latest_alarm_slot_for_a_bank() {
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n241 (128,141,3) DUMMY 0 0\n\
        242 (35,61,4) DUMMY 0 0\n-1\n0 BANK_ALARM_ON 0 0 0 241 0\n\
        1 BANK_ALARM_ON 0 0 0 242 0\n2 BANK_ALARM_ON 0 0 0 241 0\n\
        365 BANK_ALARM_OFF 241 0 0 0 0\n370 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut vm = ppc_sim::mission::Vm::new(section);
    let mut w = world(&CmpBuilder::new(1), south(128, 141));
    for _ in 0..3 {
        vm.run_frame(&mut w);
    }
    // Old checkpoints stored the alarm positions and left both DUMMY fields at zero.
    for d in &mut vm.decls {
        d.second = 0;
    }
    w.mission = Some(Box::new(vm));
    let mut saved = w.checkpoint().unwrap();
    let tag = saved.windows(4).rposition(|s| s == b"PED2").unwrap();
    saved[tag..tag + 4].copy_from_slice(b"PED1");
    let mut restored = world(&CmpBuilder::new(1), south(128, 141));
    restored.restore_checkpoint(&saved).unwrap();
    let mut vm = restored.mission.take().unwrap();
    vm.run_frame(&mut restored);
    assert_eq!(
        vm.bank_alarms,
        [
            Some([8224, 9056, 192]),
            Some([2272, 3936, 256]),
            None,
            None,
            None
        ]
    );
}

#[test]
fn checkpoints_from_before_arrowped_restore_the_unspawned_slot() {
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n252 (6800,7790,256) FUTUREPED 0 512\n-1\n\
        0 ARROWPED 252 0 -1 0 37\n1 DONOWT 0 0 0 0 0\n-1\n";
    let mut vm =
        ppc_sim::mission::Vm::new(&ppc_formats::mission::parse(text.as_bytes()).unwrap()[0]);
    vm.decls[0].handle = -1;
    vm.decls[0].second = 0;
    let mut w = world(&CmpBuilder::new(1), south(106, 122));
    w.mission = Some(Box::new(vm));
    let saved = w.checkpoint().unwrap();
    let legacy = saved.strip_suffix(b"PED2\0").unwrap();
    let mut w = world(&CmpBuilder::new(1), south(106, 122));
    w.restore_checkpoint(legacy).unwrap();
    let mut vm = w.mission.take().unwrap();
    vm.run_frame(&mut w);
    assert_eq!(
        vm.arrow.unwrap().follows,
        ppc_sim::mission::vm::Follows::Ped(0)
    );
}

#[test]
fn repeated_ped_on_rebinds_and_reset_removes_both_temporary_people() {
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n252 (8224,9056,256) FUTUREPED 0 512\n-1\n\
        0 PED_ON 252 0 -1 136 13\n1 PED_ON 252 0 -1 137 17\n2 RESET 0 0 -1 0 0\n3 DONOWT 0 0 0 0 0\n-1\n";
    let mut vm =
        ppc_sim::mission::Vm::new(&ppc_formats::mission::parse(text.as_bytes()).unwrap()[0]);
    let mut w = world(&CmpBuilder::new(1), south(128, 141));
    vm.run_frame(&mut w);
    let first = vm.decls[0].handle as usize;
    vm.run_frame(&mut w);
    let second = vm.decls[0].handle as usize;
    assert_ne!(first, second);
    assert!(w.peds.p[first].alive && w.peds.p[second].alive);
    w.mission = Some(Box::new(vm));
    let saved = w.checkpoint().unwrap();
    let mut w = world(&CmpBuilder::new(1), south(128, 141));
    w.restore_checkpoint(&saved).unwrap();
    let mut vm = w.mission.take().unwrap();
    vm.run_frame(&mut w);
    assert!(!w.peds.p[first].alive && !w.peds.p[second].alive);
    assert_eq!(w.score.score, 0);
}

#[test]
fn kill_ped_takes_him_away_without_a_body_and_he_stays_gone_across_a_checkpoint() {
    // [2]'s Dumb Kurt (9592-9600): the watcher on his death is stopped
    // before KILL_PED, or it would pay as if he had been hit. Here one
    // watcher is stopped (20) and one is left running (30).
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n252 (8224,9056,256) FUTUREPED 0 512\n-1\n\
        0 PED_ON 252 0 -1 0 0\n1 KICKSTART 20 0 -1 -1 -1\n2 KICKSTART 30 0 -1 -1 -1\n\
        3 SURVIVE 0 0 0 5 0\n4 KILL_SPEC_PROC 1 0 -1 1 0\n5 KILL_PED 252 0 0 0 0\n\
        6 SURVIVE 0 0 0 5 0\n7 IS_GOAL_DEAD 252 8 6 0 500\n8 DONOWT 0 0 0 0 0\n\
        20 IS_GOAL_DEAD 252 0 20 0 1000\n21 DONOWT 0 0 0 0 0\n\
        30 DESTROY 252 0 0 0 30000\n31 DONOWT 0 0 0 0 0\n-1\n";
    let mut vm =
        ppc_sim::mission::Vm::new(&ppc_formats::mission::parse(text.as_bytes()).unwrap()[0]);
    let mut w = world(&CmpBuilder::new(1), south(128, 141));
    vm.run_frame(&mut w);
    let slot = vm.decls[0].handle as usize;
    let serial = w.peds.p[slot].serial;
    assert!(w.peds.p[slot].alive);
    let mut ticks = 0;
    while vm.decls[0].handle != -1 {
        assert!(w.peds.find(serial).is_some(), "he stands until KILL_PED");
        assert_eq!(w.score.score, 0, "nothing pays while he lives");
        w.step(TickInput::default());
        vm.run_frame(&mut w);
        ticks += 1;
        assert!(ticks < 200, "KILL_PED never ran: {:?}", vm.running());
    }
    assert!(w.peds.find(serial).is_none(), "no body left in the pool");
    assert!(!w.peds.p.iter().any(|p| p.serial == serial));
    w.mission = Some(Box::new(vm));
    let saved = w.checkpoint().unwrap();
    let mut w = world(&CmpBuilder::new(1), south(128, 141));
    w.restore_checkpoint(&saved).unwrap();
    let mut vm = w.mission.take().unwrap();
    for _ in 0..200 {
        w.step(TickInput::default());
        vm.run_frame(&mut w);
    }
    assert!(w.peds.find(serial).is_none());
    assert!(
        vm.running().iter().all(|&(_, l, _)| l != 20),
        "the stopped watcher"
    );
    assert_eq!(
        w.score.score,
        30000 + 500,
        "the running watcher and IS_GOAL_DEAD count him gone; the stopped one never pays"
    );
}

#[test]
fn ped_sendto_walks_him_there_across_a_checkpoint_and_a_dead_walker_takes_p3() {
    // [1]'s jogger (1250-1254) walks to a TARGET and WAIT_FOR_PED pays when
    // he is there; [203]'s guards (402-414) end their loop on p3 when one
    // is killed on his way.
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n252 (8224,9056,256) FUTUREPED 0 512\n\
        253 (8480,9056,256) FUTUREPED 0 512\n260 (8224,9440,192) TARGET 0 0\n\
        261 (8480,9440,192) TARGET 0 0\n-1\n\
        0 PED_ON 252 0 -1 0 0\n1 PED_ON 253 0 -1 0 0\n2 KICKSTART 40 0 -1 -1 -1\n\
        3 SET_PED_SPEED 252 0 0 3 0\n4 PED_SENDTO 260 0 -1 252 0\n\
        5 WAIT_FOR_PED 260 0 -1 252 700\n6 KILL_PED 252 0 0 0 0\n7 DONOWT 0 0 0 0 0\n\
        40 PED_SENDTO 261 0 -1 253 0\n41 WAIT_FOR_PED 261 0 -1 253 9000\n\
        42 DONOWT 0 0 0 0 0\n-1\n";
    let mut b = CmpBuilder::new(1);
    street(&mut b, 118..140, 135..155);
    let mut vm =
        ppc_sim::mission::Vm::new(&ppc_formats::mission::parse(text.as_bytes()).unwrap()[0]);
    let mut w = world(&b, south(122, 141));
    for _ in 0..6 {
        w.step(TickInput::default());
        vm.run_frame(&mut w);
    }
    let serial = |w: &World, vm: &ppc_sim::mission::Vm, d: usize| {
        w.peds.p[vm.decls[d].handle as usize].serial
    };
    let (kurt, guard) = (serial(&w, &vm, 0), serial(&w, &vm, 1));
    let (_, y0, _, _) = w.peds.find(kurt).unwrap();
    for _ in 0..20 {
        w.step(TickInput::default());
        vm.run_frame(&mut w);
    }
    let (x1, y1, _, _) = w.peds.find(kurt).unwrap();
    assert!(y1 > y0, "he walks south, towards the TARGET");
    assert!(
        vm.running().iter().any(|&(_, l, _)| l == 5),
        "WAIT_FOR_PED waits on him: {:?}",
        vm.running()
    );
    w.mission = Some(Box::new(vm));
    let saved = w.checkpoint().unwrap();
    let mut w = world(&b, south(122, 141));
    w.restore_checkpoint(&saved).unwrap();
    let mut vm = w.mission.take().unwrap();
    assert_eq!(w.peds.find(kurt).map(|f| (f.0, f.1)), Some((x1, y1)));
    let i = w.peds.p.iter().position(|p| p.serial == guard).unwrap();
    w.peds.kill(i, None);
    let mut last = (x1, y1);
    let mut ticks = 0;
    while vm.decls[0].handle != -1 {
        last = w.peds.find(kurt).map(|f| (f.0, f.1)).unwrap();
        w.step(TickInput::default());
        vm.run_frame(&mut w);
        ticks += 1;
        assert!(ticks < 3000, "he never got there: {:?}", vm.running());
    }
    // 16.16 in the pool's pixels, half the original's.
    let (tx, ty) = (i64::from(8224) << 15, i64::from(9440) << 15);
    assert!(
        (last.0 - tx).abs() <= 16 << 16 && (last.1 - ty).abs() <= 16 << 16,
        "within half a block of the TARGET"
    );
    assert!(
        vm.running().iter().all(|&(_, l, _)| l != 41),
        "the dead guard's wait took p3"
    );
    assert_eq!(w.score.score, 700, "only the jogger's arrival pays");
}

#[test]
fn change_block_puts_a_building_in_his_way_across_a_checkpoint() {
    // [202]'s wall across the street (611 CHANGE_BLOCK 7600, 616 CHANGE_TYPE
    // 7700): the file's z 3 is layer 2, the street's; z 4 is layer 1.
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        20 (15,14,3) BLOCK_INFO 80 0\n21 (15,14,4) BLOCK_INFO 2 100\n\
        22 (16,14,4) BLOCK_INFO 7 100\n-1\n\
        0 CHANGE_BLOCK 20 0 0 0 0\n1 CHANGE_TYPE 21 0 0 0 10\n2 CHANGE_TYPE 22 0 0 0 0\n\
        3 DONOWT 0 0 0 0 0\n-1\n";
    let mut b = CmpBuilder::new(1);
    street(&mut b, 10..20, 10..20);
    let mut vm =
        ppc_sim::mission::Vm::new(&ppc_formats::mission::parse(text.as_bytes()).unwrap()[0]);
    let mut w = world(&b, south(15, 11));
    assert!(w.map.walkable(15, 14, 2));
    for _ in 0..3 {
        vm.run_frame(&mut w);
    }
    assert_eq!(w.map.ground_type(15, 14, 2), ppc_sim::map::ground::BUILDING);
    let edited = w.map.block(15, 14, 1).unwrap();
    assert_eq!(
        edited.faces,
        [0, 0, 100, 0, 1],
        "the north face, the lid kept"
    );
    assert_eq!(
        w.map.block(16, 14, 1).map(|b| b.faces),
        Some([0, 0, 0, 0, 1]),
        "a face past the lid changes nothing"
    );
    assert_eq!(w.map.edited_since(0), [(15, 14), (15, 14)]);
    assert_eq!(w.score.score, 10);
    w.mission = Some(Box::new(vm));
    let saved = w.checkpoint().unwrap();
    let mut w = world(&b, south(15, 11));
    w.restore_checkpoint(&saved).unwrap();
    assert_eq!(w.map.block(15, 14, 1).map(|b| b.faces[2]), Some(100));
    run(&mut w, Buttons::UP, 200);
    assert_eq!(
        w.player.block(),
        (15, 13),
        "stopped on the block before the new building"
    );
}

#[test]
fn a_script_explosion_goes_off_against_the_wall_with_two_fires_and_rubble_only_for_explode() {
    // [1]'s bank: `1077 PLAIN_EXPL_BUILDING 322 0 0 2 0` at a DUMMY on a
    // building. The blast is outside the north face, at the street's
    // height, with two fires along the wall (AmiGTA1's `script_explode`).
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    b.set(15, 14, 2, block(BUILDING));
    for (op, rubble) in [
        ("PLAIN_EXPL_BUILDING", false),
        ("EXPLODE", true),
        ("EXPL_NO_FIRE", false),
    ] {
        let text = format!(
            "[1]\nT, 22, nyc.cmp, 0,\n1 1\n20 (15,14,3) DUMMY 0 2\n-1\n\
             0 {op} 20 0 0 2 300\n1 DONOWT 0 0 0 0 0\n-1\n"
        );
        let mut vm =
            ppc_sim::mission::Vm::new(&ppc_formats::mission::parse(text.as_bytes()).unwrap()[0]);
        let mut w = world(&b, south(15, 6));
        w.peds.clear();
        w.traffic.clear();
        let at = |b: i32| i64::from(b * 32 + 16) << 16;
        let serial = w
            .peds
            .spawn_mission(at(15), at(14) - (22 << 16), 2, 0)
            .unwrap();
        vm.run_frame(&mut w);
        let ped = w.peds.p.iter().find(|p| p.serial == serial).unwrap();
        assert!(!ped.alive || ped.corpse, "{op}: the man at the wall dies");
        let fires: Vec<_> = w.weapons.fires.iter().filter(|f| f.ticks > 0).collect();
        assert_eq!(fires.len(), 2, "{op}: two fires");
        assert!(
            fires
                .iter()
                .all(|f| f.layer == 2 && f.y >> 16 == 14 * 32 - 4)
        );
        assert_eq!(w.marks.n_debris > 0, rubble, "{op}: rubble");
        assert_eq!(w.score.score, 300, "{op}: only p5 is paid");
        assert_eq!(vm.running()[0].1, 1, "{op}: on to p2");
        w.mission = Some(Box::new(vm));
        let saved = w.checkpoint().unwrap();
        let mut back = world(&b, south(15, 6));
        back.restore_checkpoint(&saved).unwrap();
        assert_eq!(back.weapons.fires, w.weapons.fires, "{op}: fires restored");
    }
}

#[test]
fn add_a_life_pays_and_jumps_even_at_the_limit_or_with_endless_lives() {
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n-1\n\
        0 ADD_A_LIFE 0 20 -1 -1 37\n1 DONOWT 0 0 0 0 0\n20 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut w = world(&CmpBuilder::new(1), south(15, 15));
    for (before, after) in [(4, 5), (98, 99), (99, 99), (255, 255)] {
        let mut vm = ppc_sim::mission::Vm::new(section);
        w.lives = before;
        let score = w.score.score;
        vm.run_frame(&mut w);
        assert_eq!(w.lives, after);
        assert_eq!(w.score.score - score, 37);
        assert_eq!(vm.running()[0].1, 20);
    }
}

#[test]
fn garage_dropoff_faces_away_and_frames_the_door() {
    use ppc_sim::script_world::ScriptWorld;

    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    for (turn, heading, lead) in [
        (0, 128, (0, -32)),
        (256, 64, (-32, 0)),
        (512, 0, (0, 32)),
        (768, 192, (32, 0)),
    ] {
        let mut w = world(&b, south(15, 15));
        w.view = SimView::GAME;
        w.put_in_car(0, 15, 15, 128);
        assert!(w.park_walk_out((15 * 64, 15 * 64), turn));
        assert_eq!(w.doing, Doing::OnFoot);
        assert_eq!(w.player.angle, heading);
        assert_eq!(w.camera.lead, (lead.0 << 16, lead.1 << 16));
        for _ in 0..40 {
            w.camera.follow(w.view, None);
        }
        assert_eq!(w.camera.lead, (0, 0));
    }
}

#[test]
fn garage_camera_stays_at_the_entrance_while_the_car_moves() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(16, 15));
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n191 (15,15,3) DOOR 1 11 7\n-1\n0 DOOR_ON 191 0 0 0 0\n1 DONOWT 0 0 0 0 0\n-1\n";
    let sections = ppc_formats::mission::parse(text.as_bytes()).unwrap();
    w.load_section(&sections[0]);
    assert!(w.start_mission());
    w.put_in_car(0, 16, 15, 128);
    // The view eases in on the door's mouth, to within a pixel.
    let near = |w: &World, target: (i64, i64)| {
        let c = w.view_centre();
        (c.0 - target.0).abs().max((c.1 - target.1).abs()) < 1 << 16
    };
    run(&mut w, Buttons::NONE, 120);
    let target = ((15_i64 * 32 + 37) << 16, (15_i64 * 32 + 16) << 16);
    assert!(near(&w, target), "{:?}", w.view_centre());
    let car = &mut w.driven.as_mut().unwrap().veh;
    car.y += 10 << 16;
    car.oy += 10 << 16;
    run(&mut w, Buttons::NONE, 120);
    assert!(near(&w, target), "{:?}", w.view_centre());
    let car = &mut w.driven.as_mut().unwrap().veh;
    car.x += (4_i64 * 32) << 16;
    car.ox += (4_i64 * 32) << 16;
    run(&mut w, Buttons::NONE, 2);
    assert!(!near(&w, target));
}

#[test]
fn nobody_gets_out_at_speed() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..60);
    let mut w = world(&b, south(15, 8));
    w.put_in_car(0, 15, 8, 128);
    run(&mut w, Buttons::UP, 80);
    w.step(press(Buttons::UP.with(Buttons::ENTER, true)));
    assert_eq!(w.doing, Doing::Driving);
    assert!(log_has(&mut w, "car: too fast to get out"));
}

#[test]
fn a_write_off_burns_then_blows_up() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.put_in_car(0, 15, 15, 128);
    w.damage_car(100);
    run(&mut w, Buttons::NONE, 5);
    assert!(w.driven.as_ref().unwrap().veh.fuse > 0, "burning");
    run(&mut w, Buttons::NONE, 130);
    assert!(w.driven.is_none());
    assert_eq!(w.doing, Doing::OnFoot);
    assert!(w.traffic.standing().any(|c| c.wrecked));
    // A wreck cannot be got into.
    w.step(press(Buttons::ENTER));
    assert!(log_has(&mut w, "car: no car within reach"));
}

/// The player's frame while he is over a roof: ped sprites 91..94.
fn vault_frame(w: &World) -> bool {
    w.player_frame().is_some_and(|f| (91..=94).contains(&f))
}

#[test]
fn getting_in_from_the_far_side_goes_over_the_roof() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    // Facing south, a saloon's door is on its east flank; he stands 20 px
    // to its west.
    w.park(0, 20, 0, 128);
    let car = standing(&w, 0);
    w.step(press(Buttons::ENTER));
    assert!(log_has(&mut w, "car: far side - will vault heading 64"));
    let mut vaulted = false;
    for _ in 0..120 {
        w.step(press(Buttons::NONE));
        vaulted |= vault_frame(&w);
        if w.doing == Doing::Driving {
            break;
        }
    }
    assert!(vaulted, "drawn going over the roof");
    assert_eq!(w.doing, Doing::Driving);
    let log: Vec<String> = w.drain_log().into_iter().map(|l| l.text).collect();
    assert!(
        log.iter().any(|l| l.starts_with("car: landed after state")),
        "{log:?}"
    );
    let v = &w.driven.as_ref().unwrap().veh;
    assert_eq!((v.ox, v.oy), (car.x, car.y), "the car has not moved");
}

#[test]
fn a_blocked_door_puts_him_out_over_the_roof() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.put_in_car(0, 15, 15, 128);
    // Another car hard against the door (east) flank.
    w.park(0, 16, 0, 128);
    let (x, y) = (i64::from(w.player.x), i64::from(w.player.y));
    w.step(press(Buttons::ENTER));
    assert!(log_has(
        &mut w,
        "car: door blocked by a car - over the roof, heading 128"
    ));
    assert!(matches!(w.doing, Doing::Vaulting(_)));
    assert_eq!(w.traffic.standing().count(), 2, "his car is parked first");
    assert!(vault_frame(&w));
    run(&mut w, Buttons::NONE, 80);
    assert_eq!(w.doing, Doing::OnFoot);
    assert!(log_has(&mut w, "player: landed after state"));
    assert!(
        i64::from(w.player.y) > y + (15 << 16),
        "down ahead of the front bumper, clear of the car"
    );
    // Back on his feet with the controls.
    let y0 = w.player.y;
    run(&mut w, Buttons::UP, 20);
    assert!(w.player.x != x as i32 || w.player.y != y0);
}

#[test]
fn jump_while_running_vaults_a_low_car() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.player.angle = 64;
    // Facing north, 30 px east of him: he runs into its flank.
    w.park(0, 30, 0, 0);
    let car = standing(&w, 0);
    run(&mut w, Buttons::UP, 40);
    assert!(
        i64::from(w.player.x) < car.x - (9 << 16),
        "held off the flank"
    );
    // Jump does nothing while standing.
    run(&mut w, Buttons::NONE, 1);
    w.step(press(Buttons::HANDBRAKE));
    assert_eq!(w.doing, Doing::OnFoot);
    assert!(!log_has(&mut w, "player: jump"));
    run(&mut w, Buttons::UP, 2);
    w.step(press(Buttons::UP.with(Buttons::HANDBRAKE, true)));
    assert!(log_has(&mut w, "player: jump - vaulting car 0"));
    run(&mut w, Buttons::UP, 60);
    assert_eq!(w.doing, Doing::OnFoot);
    assert!(log_has(&mut w, "player: landed after state 3"));
    assert!(
        i64::from(w.player.x) > car.x + (7 << 16),
        "over to the far side"
    );
}

#[test]
fn jump_under_a_bus_slides_him_out() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.player.angle = 64;
    // A bus parked over him, facing north: he is under its middle.
    w.park(1, 0, 0, 0);
    let bus = standing(&w, 0);
    run(&mut w, Buttons::UP, 1);
    w.step(press(Buttons::UP.with(Buttons::HANDBRAKE, true)));
    assert!(log_has(&mut w, "player: jump - sliding under car 0"));
    assert_eq!(w.player_frame(), Some(41));
    run(&mut w, Buttons::NONE, 80);
    assert_eq!(w.doing, Doing::OnFoot);
    assert!(log_has(&mut w, "player: out from under"));
    assert!(
        i64::from(w.player.x) > bus.x + (8 << 16),
        "out on the east side"
    );
}

#[test]
fn walking_into_water_drowns_him() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..15);
    // Open water south of the street, on the street's layer.
    for x in 5..25 {
        for y in 15..20 {
            b.set(x, y, 2, block(0x10));
        }
    }
    let mut w = world(&b, south(15, 13));
    run(&mut w, Buttons::UP, 80);
    assert!(matches!(w.doing, Doing::Drowning(_)), "{:?}", w.doing);
    assert!(log_has(&mut w, "player: in the water at (15,15)"));
    assert_eq!(w.player_frame(), None, "gone under");
    assert!(w.health < 100);
    run(&mut w, Buttons::NONE, 80);
    assert!(log_has(&mut w, "player: wasted - drowned"));
    assert_eq!(w.doing, Doing::OnFoot);
    assert_eq!(w.health, 100);
    assert_eq!(w.player.block(), (15, 13), "back at the start");
}

#[test]
fn fence_next_to_water_stops_walker_from_falling_in() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..15);
    // Open water south of the street on layer 1 (with air on layer 2, like a quay),
    // guarded by a fence along the north edge of row 15 on layer 2.
    for x in 5..25 {
        for y in 15..20 {
            b.set(x, y, 1, block(0x10));
        }
        let mut fence = block(FLAT); // air ground on layer 2, flat fence on north edge
        fence.faces = [0, 0, 46, 0, 0];
        b.set(x, 15, 2, fence);
    }

    // 1. Modern twin-stick controls: walk south against the fence while rotating aim (mouse).
    let mut w = world(&b, south(15, 13));
    for tick in 0..120 {
        let aim = ((tick * 7) & 255) as u8;
        w.step(
            TickInput::new(Buttons::NONE).with_twin_stick(ppc_sim::input::TwinStick {
                move_x: 0,
                move_y: 127,
                aim_angle: Some(aim),
            }),
        );
        assert_eq!(
            w.doing,
            Doing::OnFoot,
            "tick {tick}: should not fall through fence into water"
        );
        assert!(w.player.block().1 <= 14, "tick {tick}: held north of fence");
    }
    assert_eq!(w.player.block().1, 14, "reached the fence");

    // 2. Classic controls: walk south against the same fence.
    let mut classic = world(&b, south(15, 13));
    run(&mut classic, Buttons::UP, 120);
    assert_eq!(classic.doing, Doing::OnFoot);
    assert_eq!(classic.player.block().1, 14, "held north of fence");
}

#[test]
fn drowning_player_can_fire() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..15);
    for x in 5..25 {
        for y in 15..20 {
            b.set(x, y, 2, block(0x10));
        }
    }
    let mut w = world(&b, south(15, 13));
    run(&mut w, Buttons::UP, 80);
    assert!(matches!(w.doing, Doing::Drowning(_)));
    w.arms.give(1, 5);
    run(&mut w, Buttons::FIRE, 5);
    assert!(w.arms.punch_left > 0 || !w.weapons.shots.is_empty());
}

/// A rectangle of railway on layer 2, x 10..=40 and y 10..=20, with a
/// spawning station (hint 7) on the top side and a plain one (6) on the
/// bottom.
fn rail_loop() -> CmpBuilder {
    let mut b = CmpBuilder::new(1);
    let rail = |b: &mut CmpBuilder, x: u8, y: u8, hint: u8| {
        let mut r = block(FIELD);
        r.type_map_ext = RAILWAY | hint;
        b.set(x, y, 2, r);
    };
    for x in 10..=40 {
        rail(&mut b, x, 10, if x == 25 { 7 } else { 0 });
        rail(&mut b, x, 20, if x == 25 { 6 } else { 0 });
    }
    for y in 11..20 {
        rail(&mut b, 10, y, 0);
        rail(&mut b, 40, y, 0);
    }
    b
}

#[test]
fn a_train_runs_round_its_loop_and_stops_at_stations() {
    let b = rail_loop();
    let mut w = world(&b, south(5, 5));
    assert_eq!(w.trains.trains.len(), 1);
    assert!(!w.trains.trains[0].tram);
    let s0 = w.trains.trains[0].s;
    let mut stops = 0;
    for _ in 0..12_000 {
        w.step(TickInput::default());
        stops += w
            .drain_log()
            .iter()
            .filter(|l| l.text.contains("stops at"))
            .count();
    }
    assert!(stops >= 2, "it stopped at both stations ({stops} stops)");
    assert_ne!(w.trains.trains[0].s, s0);
}

/// [`rail_loop`]'s loop as tram track let into a street, as SANB's is.
fn tram_loop() -> CmpBuilder {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..46, 5..26);
    let mut rail = |x: u8, y: u8, hint: u8| {
        let mut r = block(ROAD);
        r.type_map_ext = RAILWAY | hint;
        b.set(x, y, 2, r);
    };
    for x in 10..=40 {
        rail(x, 10, if x == 25 { 7 } else { 0 });
        rail(x, 20, if x == 25 { 6 } else { 0 });
    }
    for y in 11..20 {
        rail(10, y, 0);
        rail(40, y, 0);
    }
    b
}

#[test]
fn a_car_drives_over_tram_track_but_not_train_track() {
    use ppc_sim::traffic::roads;
    // South from (15, 7), over the track at y 10.
    let drive = |b: &CmpBuilder| {
        let mut w = world(b, south(15, 7));
        w.put_in_car(0, 15, 7, 128);
        run(&mut w, Buttons::UP, 150);
        (w.player.block().1, w)
    };
    let (y, w) = drive(&tram_loop());
    assert!(y > 12, "stopped at y {y}");
    // The traffic is still not routed along it.
    assert!(!roads::drivable(&w.map, 15, 10, 2));
    assert_eq!(roads::nav_dirs(&w.map, 15, 10, 2), 0);

    // The same street with the train's kind of track in it.
    let mut b = tram_loop();
    for x in 10..=40 {
        let mut r = block(FIELD);
        r.type_map_ext = RAILWAY;
        b.set(x, 10, 2, r);
    }
    let (y, _) = drive(&b);
    assert!(y < 10, "onto the train's track at y {y}");
}

#[test]
fn a_standing_tram_stops_a_car() {
    let mut w = world(&tram_loop(), south(15, 7));
    w.cars.push(CarInfo {
        model: 12,
        width: 44,
        length: 120,
        ..bus()
    });
    assert!(w.trains.trains[0].tram);
    let tram = w.trains.carriage(0, 0);
    let (bx, by) = ((tram.body.0 >> 21) as i32, (tram.body.1 >> 21) as i32);
    assert_eq!(by, 10);
    // South at its side: the car stops against it.
    w.put_in_car(0, bx, 7, 128);
    run(&mut w, Buttons::UP, 150);
    assert!(w.player.block().1 < by, "through the tram");
    assert!(w.drain_log().iter().any(|l| l.text.contains("wall hit")));

    // Once it is wrecked the fleet's wreck stands there, not the tram.
    let mut events = Vec::new();
    w.trains.wreck(0, &mut events);
    w.put_in_car(0, bx, 7, 128);
    run(&mut w, Buttons::UP, 150);
    assert!(w.player.block().1 > by, "the tram is still there");
}

#[test]
fn an_open_line_has_no_trains() {
    let mut b = rail_loop();
    // Break the loop.
    b.set(10, 15, 2, Block::default());
    let w = world(&b, south(5, 5));
    assert!(w.trains.trains.is_empty());
}

#[test]
fn same_script_same_hashes() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..40, 5..40);
    b.set(20, 20, 2, block(BUILDING));
    let script = Script::parse(
        "0 1 0 50\n1 1 0 30\n-1 1 1 40\npark 0 30 0 64\nenter\nwait 80\nrun 100 1 0 1 1\nrun 60 0 1 0 0\n",
    )
    .unwrap();
    let opts = RunOptions {
        ticks: None,
        hash_every: Some(25),
    };
    let a = replay::run(&mut world(&b, south(10, 10)), &script, opts, |_, _| {});
    let b2 = replay::run(&mut world(&b, south(10, 10)), &script, opts, |_, _| {});
    assert!(a.hashes.len() > 10);
    assert_eq!(a.hashes, b2.hashes);
    assert!(a.log.iter().any(|l| l.text.contains("car: in")));
}

#[test]
fn a_recording_replays_the_run() {
    use ppc_formats::cmp::StartupObject;
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..40, 5..40);
    // A car parked by the map (not by a script fixture), beside the start:
    // original px (64 a block), height 383 - 128 for layer 2, facing south.
    b.object(StartupObject {
        x: 11 * 64 + 32,
        y: 10 * 64 + 32,
        z: 383 - 128,
        kind: 0,
        remap: 128,
        rotation: 512,
        pitch: 0,
        roll: 0,
    });
    let script = Script::parse(
        "0 1 0 5\nenter\nwait 80\nrun 120 1 0 1 0\nrun 40 1 0 0 1\nrun 80 0 1 -1 0\n",
    )
    .unwrap();
    let opts = RunOptions {
        ticks: None,
        hash_every: Some(50),
    };
    let mut live = world(&b, south(10, 10));
    assert_eq!(live.traffic.standing().count(), 1);
    let mut rec = InputLog::default();
    let report = replay::run_recorded(&mut live, &script, opts, &mut rec, |_, _| {});
    assert!(report.log.iter().any(|l| l.text.contains("car: in")));
    let mut played = world(&b, south(10, 10));
    let hashes = replay::play(&mut played, &rec, report.ticks, Some(50));
    assert_eq!(hashes, report.hashes, "the recording reproduces every hash");
}

/// Pavement both sides of a north-south road: blocks x 5..45, y 5..45, the
/// road at x 24 and 25.
fn pavements() -> CmpBuilder {
    let mut b = CmpBuilder::new(1);
    let floor = Block {
        faces: [0, 0, 0, 0, 1],
        ..Block::default()
    };
    for x in 5..45 {
        for y in 5..45 {
            let kind = if (24..26).contains(&x) {
                ROAD
            } else {
                PAVEMENT
            };
            b.set(x, y, 1, floor).set(x, y, 2, block(kind));
        }
    }
    b
}

#[test]
fn the_crowd_comes_on_at_the_pavements() {
    use ppc_sim::map::ground;
    let mut w = world(&pavements(), south(20, 25));
    let mut was: Vec<bool> = w.peds.p.iter().map(|p| p.alive).collect();
    let mut seen = 0;
    for _ in 0..600 {
        w.step(TickInput::default());
        for (i, p) in w.peds.p.iter().enumerate() {
            if p.alive && !was[i] {
                seen += 1;
                let g = w
                    .map
                    .nav_ground((p.x >> 21) as i32, (p.y >> 21) as i32, p.layer);
                assert_eq!(
                    g,
                    ground::PAVEMENT,
                    "ped {i} came on at {:?}",
                    (p.x >> 21, p.y >> 21)
                );
            }
            was[i] = p.alive;
        }
    }
    let about = w.peds.count();
    assert!(seen >= 10 && about >= 10, "{seen} came on, {about} about");
}

#[test]
fn a_car_runs_a_ped_over() {
    let mut w = world(&pavements(), south(25, 8));
    w.peds.clear();
    // Lying in the road 4 blocks ahead: killed under the car, but not
    // counted as run over (AmiGTA1's ram).
    w.drop_ped(0, 128, 0);
    let i = w.peds.p.iter().position(|p| p.alive).unwrap();
    w.peds.p[i].down = 1000;
    w.put_in_car(0, 25, 8, 128);
    // Looked at as it happens: a body left behind out of sight is cleared
    // and its slot given to somebody new.
    let under = (0..100).find(|_| {
        w.step(press(Buttons::UP));
        w.peds.p[i].corpse
    });
    assert!(under.is_some(), "drove over him and he lives");
    assert!(
        !log_has(&mut w, "car: ran over"),
        "a man lying down counted"
    );
    // Standing in the road just ahead of the moving car: no time to get
    // out of the way, and he counts.
    let v = w.driven.as_ref().unwrap().veh.clone();
    assert!(v.vy > 4 << 16, "not up to speed");
    let at = (v.ox, v.oy + (48 << 16));
    assert!(w.peds.drop_ped(at.0, at.1, 2, 64, -1, 0));
    let j = w
        .peds
        .p
        .iter()
        .position(|p| p.alive && (p.x, p.y) == at)
        .unwrap();
    let hit = (0..10).find(|_| {
        w.step(press(Buttons::UP));
        log_has(&mut w, "car: ran over 1 - ")
    });
    assert!(hit.is_some(), "never hit him");
    assert!(w.peds.p[j].corpse);
}

#[test]
fn taking_a_car_drags_its_driver_out() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.peds.clear();
    w.park(0, -20, 0, 128);
    // Somebody at the wheel of it.
    let k = w.traffic.cars.iter().position(|c| !c.done).unwrap();
    w.traffic.cars[k].driver = true;
    w.step(press(Buttons::ENTER));
    assert!(log_has(&mut w, "car: somebody is at the wheel"));
    run(&mut w, Buttons::NONE, 100);
    assert_eq!(w.doing, Doing::Driving);
    assert!(log_has(&mut w, "car: dragged the driver out (ped "));
    // Pulled out of the door and left lying beside the car...
    let car = w.driven.as_ref().unwrap().veh.clone();
    let near = |p: &ppc_sim::peds::Ped| {
        (p.x - car.ox).abs() < (48 << 16) && (p.y - car.oy).abs() < (48 << 16)
    };
    let i = w
        .peds
        .p
        .iter()
        .position(|p| p.alive && p.down > 0 && near(p))
        .expect("the driver lying by the car");
    // ...then up and walking.
    run(&mut w, Buttons::NONE, 150);
    let p = &w.peds.p[i];
    assert!(p.alive && !p.corpse && p.down == 0, "{p:?}");
}

#[test]
fn a_ped_in_the_water_drowns() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..15);
    for x in 5..25 {
        for y in 15..20 {
            b.set(x, y, 2, block(0x10));
        }
    }
    let mut w = world(&b, south(15, 13));
    w.peds.clear();
    w.drop_ped(0, 80, 0);
    let i = w.peds.p.iter().position(|p| p.alive).unwrap();
    w.step(TickInput::default());
    assert!(log_has(
        &mut w,
        &format!("ped: {i} in the water at (15,16)")
    ));
    assert!(!w.peds.p[i].shown(), "gone under");
    run(&mut w, Buttons::NONE, ppc_sim::peds::DROWN_TICKS as u32 + 2);
    assert!(log_has(&mut w, &format!("ped: {i} drowned")));
    assert_eq!(w.peds.stats.drowned, 1);
}

/// Is `(x, y)` inside the body of the car at `(cx, cy)` facing `face`, with
/// `m` px taken off all round?
fn in_body(ci: &CarInfo, (cx, cy): (i64, i64), face: i32, (x, y): (i64, i64), m: i64) -> bool {
    use ppc_fixed::trig::{cos, sin};
    let (hl, hw) = ppc_sim::cars::half_size(ci);
    let (s, c) = (i64::from(sin(face)), i64::from(cos(face)));
    let (dx, dy) = ((x - cx) >> 16, (y - cy) >> 16);
    let (along, across) = ((dx * s - dy * c) >> 14, (dx * c + dy * s) >> 14);
    along.abs() < i64::from(hl) - m && across.abs() < i64::from(hw) - m
}

/// A street from x 5 to 44 with a car, `model` at `face`, in the middle of
/// block (20,20), and a man walking at it from the west, `off` px off its
/// centre, for up to 1200 ticks. `kind` is the ground of each row. Where he
/// was when he had got 24 px past the car, or a block and a half back from
/// it, or a row off `rows`, as `(x, y)` px from the car's centre.
fn walk_at_car(
    kind: impl Fn(u8) -> u16,
    rows: std::ops::Range<u8>,
    model: usize,
    face: i32,
    off: i64,
) -> (i64, i64) {
    let floor = Block {
        faces: [0, 0, 0, 0, 1],
        ..Block::default()
    };
    let mut b = CmpBuilder::new(1);
    for x in 5..45 {
        for y in 16..25 {
            b.set(x, y, 1, floor).set(x, y, 2, block(kind(y)));
        }
    }
    let px = |v: i64| v << 16;
    let mut w = world(&b, south(25, 20));
    w.peds.clear();
    w.peds.set_cap(0);
    let car = (px(20 * 32 + 16), px(20 * 32 + 16));
    w.traffic
        .abandon(&w.cars, model, car.0, car.1, face, 2, -1, 0);
    assert!(
        w.peds
            .drop_ped(px(18 * 32 + 16), car.1 + px(off), 2, 64, -1, 0)
    );
    let i = w.peds.p.iter().position(|p| p.alive).unwrap();
    let (mut last, mut turns) = (64, 0);
    for t in 0..1200 {
        // On his feet and walking east, keeping on at it.
        let p = &mut w.peds.p[i];
        assert!(p.alive);
        (p.down, p.speed) = (0, p.speed.max(1));
        if t == 0 {
            p.angle = 64;
        }
        w.step(TickInput::default());
        let p = &w.peds.p[i];
        let at = ((p.x - car.0) >> 16, (p.y - car.1) >> 16);
        assert!(
            !in_body(&w.cars[model], car, face, (p.x, p.y), 1),
            "face {face} off {off} tick {t}: in the car at {at:?}"
        );
        let d = (p.angle - last) & 255;
        turns += u32::from(d.min(256 - d) >= 32);
        last = p.angle;
        let row = (p.y >> 21) as u8;
        if at.0 > 24 || at.0 < -64 || !rows.contains(&row) {
            assert!(turns <= 12, "face {face} off {off}: {turns} sharp turns");
            return at;
        }
    }
    panic!("face {face} off {off}: still at the car");
}

#[test]
fn a_passer_by_turns_along_a_parked_car() {
    // As `GTA8.EXE`'s do (`ped_parked_cars`): some go on past it and some
    // turn back, none through it, and none takes to the road when there is
    // pavement beside the car.
    let kind = |y| {
        if (18..23).contains(&y) {
            PAVEMENT
        } else {
            ROAD
        }
    };
    let (mut past, mut back) = (0, 0);
    for face in [0, 32, 64, 100] {
        for off in [-12, -9, -6, -3, 0, 3, 5, 9, 12] {
            let (x, y) = walk_at_car(kind, 18..23, 0, face, off);
            if x > 24 {
                past += 1;
            } else if x < -64 {
                back += 1;
            } else {
                panic!("face {face} off {off}: on the road at {x},{y}");
            }
        }
    }
    assert!(past > 0 && back > 0, "{past} past it, {back} back");
}

#[test]
fn a_car_that_fills_the_pavement_sends_a_passer_by_over_the_road_or_back() {
    // One block of pavement between a wall and one block of road, with
    // pavement beyond it, as in `ped_parked_cars`.
    let kind = |y| match y {
        ..=19 => BUILDING,
        21 => ROAD,
        _ => PAVEMENT,
    };
    for (model, face) in [(1, 0), (0, 64)] {
        let (mut road, mut back) = (0, 0);
        for off in -12..=12 {
            let (x, y) = walk_at_car(kind, 20..21, model, face, off);
            assert!(x < 24, "face {face} off {off}: squeezed by at {x},{y}");
            if x < -64 {
                back += 1;
            } else {
                road += 1;
            }
        }
        assert!(
            road > 0 && back > 0,
            "face {face}: {road} over, {back} back"
        );
    }
}

#[test]
fn a_car_across_the_whole_pavement_turns_a_passer_by_back() {
    // One block of pavement with two of road either side, too wide to cross,
    // and a bus across it.
    let kind = |y| if y == 20 { PAVEMENT } else { ROAD };
    for off in [-12, -6, 0, 6, 12] {
        let (x, y) = walk_at_car(kind, 20..21, 1, 0, off);
        assert!(x < -64, "off {off}: at {x},{y}");
    }
}

#[test]
fn nobody_spins_on_the_spot() {
    // A crowd on pavements between a road and a wall of buildings, for a
    // minute. A sidestep bends a man's heading a quarter turn; it must not
    // pile up into a spin, nor flick back and forth along a kerb.
    let mut b = pavements();
    for x in 30..34 {
        for y in 5..45 {
            b.set(x, y, 2, block(BUILDING));
        }
    }
    let mut w = world(&b, south(27, 20));
    w.park(0, 40, 0, 0);
    let n = w.peds.p.len();
    let mut last: Vec<Option<i32>> = vec![None; n];
    let mut turning = vec![0; n];
    let mut worst = (0, 0, 0);
    let mut crowded = 0;
    for t in 0..3000 {
        w.step(TickInput::default());
        // A Hare Krishna line may take slots beyond the crowd's.
        last.resize(w.peds.p.len(), None);
        turning.resize(w.peds.p.len(), 0);
        for (i, p) in w.peds.p.iter().enumerate() {
            let walking = p.alive && !p.corpse && p.down == 0 && p.speed > 0;
            let a = walking.then_some(p.angle);
            match (last[i], a) {
                (Some(l), Some(a)) => {
                    let d = (a - l) & 255;
                    if d.min(256 - d) >= 32 {
                        turning[i] += 1;
                        if turning[i] > worst.0 {
                            worst = (turning[i], i, t);
                        }
                    } else {
                        turning[i] = 0;
                    }
                }
                _ => turning[i] = 0,
            }
            last[i] = a;
        }
        crowded += w.peds.p.iter().filter(|p| p.alive && p.dodging()).count();
    }
    assert!(crowded > 100, "nobody sidestepped ({crowded}): not a test");
    assert!(
        worst.0 <= 8,
        "ped {} turned hard on {} ticks running, to tick {}",
        worst.1,
        worst.0,
        worst.2
    );
}

/// A press and release of the special key, `hold` ticks down.
fn tab(w: &mut World, hold: u32) {
    run(w, Buttons::SPECIAL, hold);
    run(w, Buttons::NONE, 5);
}

#[test]
fn the_special_key_works_the_siren_then_sounds_it() {
    use ppc_sim::cars::{DELTA_LIGHT0, Siren};
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..40);
    let cmp = Cmp::parse(&b.build()).unwrap();
    let police = CarInfo {
        model: 4,
        ..saloon()
    };
    let mut w = World::new(
        SimMap::new(cmp, WallTiles::gta(1)),
        vec![saloon(), police],
        SimView::GAME,
        south(15, 8),
    );
    w.put_in_car(1, 15, 8, 128);
    w.drain_log();
    let siren = |w: &World| w.driven.as_ref().unwrap().siren;
    let lights = |w: &World| w.driven_look().unwrap().0 & (3 << DELTA_LIGHT0);
    assert_eq!(lights(&w), 0, "dark until the siren is on");

    // The first press puts it on, and holding that press does not sound it.
    tab(&mut w, 30);
    assert_eq!(siren(&w), Siren::On);
    assert!(log_has(&mut w, "special key - siren on (model 4)"));
    // The lights take turns, ten ticks each.
    let a = lights(&w);
    run(&mut w, Buttons::NONE, 10);
    let b2 = lights(&w);
    assert!(a.count_ones() == 1 && b2.count_ones() == 1 && a != b2);

    // A press after that sounds it while held; letting go goes back to on.
    run(&mut w, Buttons::SPECIAL, 20);
    assert_eq!(siren(&w), Siren::Sounding);
    assert!(log_has(&mut w, "special key - siren sounding (model 4)"));
    run(&mut w, Buttons::NONE, 1);
    assert_eq!(siren(&w), Siren::On);
    assert!(log_has(&mut w, "special key - siren on (model 4)"));

    // Getting out puts it out.
    run(&mut w, Buttons::ENTER, 1);
    run(&mut w, Buttons::NONE, 1);
    assert!(matches!(w.doing, Doing::Exiting(_)), "{:?}", w.doing);
    assert_eq!(siren(&w), Siren::Off);
}

#[test]
fn the_special_key_is_a_horn_in_a_car_and_a_shout_on_foot() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..40);
    let mut w = world(&b, south(15, 8));
    tab(&mut w, 3);
    assert!(log_has(&mut w, "special key - a shout"));
    w.put_in_car(0, 15, 8, 128);
    run(&mut w, Buttons::SPECIAL, 50);
    assert!(w.driven.as_ref().unwrap().horn, "held down, it sounds");
    run(&mut w, Buttons::NONE, 1);
    assert!(!w.driven.as_ref().unwrap().horn);
    let log = w.drain_log();
    assert!(
        log.iter()
            .any(|l| l.text == "special key - horn down (model 0)")
    );
    assert!(
        log.iter()
            .any(|l| l.text == "special key - horn up (model 0)")
    );
    assert!(!log.iter().any(|l| l.text.contains("siren")));
}

#[test]
fn heavy_bodies_take_less_from_a_bullet_and_any_finishes_at_75() {
    use ppc_sim::weapons::bullet_damage;
    let car = saloon();
    assert_eq!(bullet_damage(&car, 0), 5);
    assert_eq!(bullet_damage(&car, 80), 20);
    let bus = CarInfo { vtype: 0, ..bus() };
    assert_eq!(bullet_damage(&bus, 50), 2);
    assert_eq!(bullet_damage(&bus, 75), 25);
}

#[test]
fn the_top_up_gives_every_gun_99_rounds_once_a_press() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..40);
    let mut w = world(&b, south(15, 8));
    w.give_weapon(1, 3);
    run(&mut w, Buttons::ALL_WEAPONS, 5);
    assert_eq!(w.arms.ammo, [0, 99, 99, 99, 99]);
    assert_eq!(w.arms.weapon, 1, "the gun in hand stays");
    // Held, it does not count as pressed again.
    w.arms.ammo[1] = 10;
    run(&mut w, Buttons::ALL_WEAPONS, 3);
    assert_eq!(w.arms.ammo[1], 10);
    let log = w.drain_log();
    assert_eq!(
        log.iter()
            .filter(|l| l.text.starts_with("cheat: keypad-*"))
            .count(),
        1
    );
}

#[test]
fn crates_open_by_shot_car_or_blast_and_powerups_obey_caps() {
    use ppc_sim::pickups::{PickupState, kind};
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..30, 5..30);
    let mut w = world(&b, south(15, 15));

    // Place a pistol crate 1 block south and shoot it open.
    w.drop_crate(0, 1, kind::PISTOL, 0);
    assert_eq!(w.pickups.p[0].state, PickupState::Crate);
    w.give_weapon(1, 5);
    run(&mut w, Buttons::FIRE, 10);
    assert_eq!(w.pickups.p[0].state, PickupState::Open);
    assert!(
        w.pickups
            .smashes
            .iter()
            .any(|s| s.frame().is_some_and(|f| (1..=12).contains(&f))),
        "shooting a crate should play the smashed crate animation"
    );
    // Advance until the smash animation finishes.
    run(
        &mut w,
        Buttons::NONE,
        ppc_sim::pickups::CRATE_SMASH_LIFE as u32,
    );
    assert!(
        w.pickups.smashes.iter().all(|s| s.frame().is_none()),
        "smash animation should finish and clear"
    );

    // Refused when ammo is already 99; taken when below 99.
    w.arms.ammo[1] = 99;
    run(&mut w, Buttons::UP, 24);
    assert_eq!(w.pickups.p[0].state, PickupState::Open);
    w.arms.ammo[1] = 50;
    run(&mut w, Buttons::NONE, 2);
    assert_eq!(w.pickups.p[0].state, PickupState::Gone);
    assert_eq!(w.arms.ammo[1], 70);

    // Armour, multiplier, life, jail-free, bribe, speed, and frenzy.
    let (bx, by) = w.player.block();
    for (k, amt) in [
        (kind::ARMOUR, 5),
        (kind::MULTIPLIER, 1),
        (kind::LIFE, 2),
        (kind::JAILFREE, 1),
        (kind::SPEED, 1),
        (kind::BRIBE, 1),
    ] {
        w.pickups.p.clear();
        w.drop_crate(0, 0, k, amt);
        w.pickups.p[0].state = PickupState::Open;
        if k == kind::BRIBE {
            w.score.force_level(2);
        }
        run(&mut w, Buttons::NONE, 1);
        assert_eq!(
            w.pickups.p[0].state,
            PickupState::Gone,
            "failed to take kind {k} at ({bx},{by})"
        );
    }
    assert_eq!(w.armour, 5);
    assert_eq!(w.score.multiplier, 2);
    assert_eq!(w.lives, 6);
    assert!(w.jail_free);
    assert!(w.player_speed > 0);
    assert_eq!(w.score.level, 0);

    // Endless weapon from kill frenzy restores previous ammo on expiry.
    w.arms.give(1, 12);
    w.arms.give_endless(2, 5);
    assert_eq!(w.arms.weapon, 2);
    assert_eq!(w.arms.ammo[2], 99);
    run(&mut w, Buttons::FIRE, 3);
    assert_eq!(w.arms.ammo[2], 99);
    run(&mut w, Buttons::NONE, 5);
    assert_eq!(w.arms.inf_ticks, 0);
    assert_eq!(w.arms.weapon, 1);
    assert_eq!(w.arms.ammo[1], 12);
}

#[test]
fn a_frenzy_crate_gives_its_gun_endless_and_the_frenzy_clock_counts_script_frames() {
    use ppc_sim::pickups::{PickupState, kind};
    use ppc_sim::script_world::ScriptWorld;
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..30, 5..30);
    let mut w = world(&b, south(15, 15));
    w.arms.give(1, 12);

    // `POWERUP 2 110`: the machine gun, endless for 10 script frames.
    w.drop_crate(0, 0, kind::MG, 110);
    w.pickups.p[0].state = PickupState::Open;
    run(&mut w, Buttons::NONE, 1);
    assert_eq!(w.pickups.p[0].state, PickupState::Gone);
    assert_eq!((w.arms.weapon, w.arms.ammo[2]), (2, 99));
    assert!(w.in_frenzy());
    // A second frenzy crate waits while the gun is endless.
    w.pickups.p.clear();
    w.drop_crate(0, 0, kind::PISTOL, 300);
    w.pickups.p[0].state = PickupState::Open;
    run(&mut w, Buttons::NONE, 2);
    assert_eq!(w.pickups.p[0].state, PickupState::Open, "refused");
    w.pickups.p.clear();
    // Ten script frames are twenty ticks; then the pistol is back.
    run(&mut w, Buttons::NONE, 18);
    assert_eq!(w.arms.inf_ticks, 0);
    assert_eq!((w.arms.weapon, w.arms.ammo[1], w.arms.ammo[2]), (1, 12, 0));
    // Now one is taken: the pistol, endless for 200 frames, until
    // STOP_FRENZY ends it at once.
    w.drop_crate(0, 0, kind::PISTOL, 300);
    w.pickups.p[0].state = PickupState::Open;
    run(&mut w, Buttons::NONE, 1);
    assert_eq!(w.pickups.p[0].state, PickupState::Gone, "now taken");
    assert!(w.arms.inf_ticks > 390);
    ScriptWorld::stop_endless(&mut w);
    assert_eq!(
        (w.arms.inf_ticks, w.arms.weapon, w.arms.ammo[1]),
        (0, 1, 12)
    );

    // Kind 14 gives nothing (what it does is not known yet).
    w.pickups.p.clear();
    w.drop_crate(0, 0, kind::FRENZY, 5);
    w.pickups.p[0].state = PickupState::Open;
    run(&mut w, Buttons::NONE, 1);
    assert_eq!(w.pickups.p[0].state, PickupState::Gone);
    assert_eq!((w.arms.inf_ticks, w.arms.weapon), (0, 1));

    // The timed clock: 2 seconds shown is 50 script frames, one a game
    // frame (every other tick); it loads the cannon and is a frenzy.
    ScriptWorld::kf_clock(&mut w, 0, 50);
    assert!(w.in_frenzy());
    assert_eq!(w.kf_seconds(), Some(2));
    run(&mut w, Buttons::NONE, 2);
    assert_eq!(w.kf_clock[0], 49);
    assert_eq!(w.kf_seconds(), Some(1));
    // The general clock shows only while the timed one is down.
    ScriptWorld::kf_clock(&mut w, 1, 250);
    assert_eq!(w.kf_seconds(), Some(1));
    // Busted takes the timed clock down, not the general one.
    w.busted();
    assert_eq!(w.kf_clock[0], -1);
    assert!(w.kf_clock[1] >= 0);
    assert_eq!(w.kf_seconds(), Some(10));
    ScriptWorld::kf_clock(&mut w, 1, -1);
    assert_eq!(w.kf_seconds(), None);
}

#[test]
fn running_over_a_crate_plays_smash_animation_even_when_taken_immediately() {
    use ppc_sim::pickups::{CRATE_SMASH_LIFE, PickupState, kind};
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..30, 5..30);
    let mut w = world(&b, south(15, 15));
    w.park(0, -20, 0, 128);
    w.step(press(Buttons::ENTER));
    run(&mut w, Buttons::NONE, 100);
    assert_eq!(w.doing, Doing::Driving);

    // Place a pistol crate 1 block south of the car and drive over it.
    w.drop_crate(0, 1, kind::PISTOL, 0);
    assert_eq!(w.pickups.p[0].state, PickupState::Crate);
    let mut saw_smash = false;
    for _ in 0..80 {
        w.step(press(Buttons::UP));
        if w.pickups.p[0].state == PickupState::Gone {
            saw_smash = w.pickups.smashes.iter().any(|s| s.frame() == Some(1));
            break;
        }
    }
    assert_eq!(w.pickups.p[0].state, PickupState::Gone);
    assert!(
        saw_smash,
        "running over a crate should start the smash animation at frame 1"
    );
    // Advance until the smash animation completes.
    run(&mut w, Buttons::NONE, CRATE_SMASH_LIFE as u32);
    assert!(
        w.pickups.smashes.iter().all(|s| s.frame().is_none()),
        "smash animation should finish after CRATE_SMASH_LIFE ticks"
    );
}

#[test]
fn police_arrest_on_foot_and_jail_free_key_saves_weapons_and_multiplier() {
    use ppc_sim::script_world::ScriptWorld;
    use ppc_sim::world::Card;
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..30, 5..30);
    let mut w = world(&b, south(15, 15));
    w.peds.clear();
    w.score.force_level(1);
    w.score.multiplier = 4;
    w.armour = 5;
    w.give_weapon(1, 20);
    w.jail_free = true;

    // Spawn a cop on foot right next to the player with no arrest wait.
    let (px, py, pl) = (i64::from(w.player.x), i64::from(w.player.y), w.player.layer);
    assert!(w.peds.spawn_cop(px + (4 << 16), py, pl, 192));
    let ci = w.peds.last.unwrap();
    w.peds.p[ci].arrest_wait = 0;
    w.peds.p[ci].exit_wait = 0;

    // Without fire held, the cop arrests him on foot -> FOOT_ARREST_TICKS -> BUSTED.
    run(&mut w, Buttons::NONE, 5);
    assert!(w.foot_arrest > 0);
    assert!(!w.player_arrested());
    run(&mut w, Buttons::NONE, 20);
    assert_eq!(w.card, Card::Busted);
    assert!(w.player_arrested());
    // Jail free key preserved his multiplier, armour, and pistol!
    assert_eq!(w.score.multiplier, 4);
    assert_eq!(w.armour, 5);
    assert_eq!(w.arms.ammo[1], 20);
    run(&mut w, Buttons::NONE, ppc_sim::world::BUST_TICKS as u32 + 2);
    assert_eq!(w.card, Card::None);
    assert!(!w.player_arrested());
    assert!(!w.jail_free, "key is consumed after the bust");

    // Second bust without the key halves multiplier and strips weapons & armour.
    w.score.force_level(1);
    assert!(w.peds.spawn_cop(
        i64::from(w.player.x) + (4 << 16),
        i64::from(w.player.y),
        w.player.layer,
        192
    ));
    let ci = w.peds.last.unwrap();
    w.peds.p[ci].arrest_wait = 0;
    w.peds.p[ci].exit_wait = 0;
    run(&mut w, Buttons::NONE, 25);
    assert_eq!(w.card, Card::Busted);
    assert_eq!(w.score.multiplier, 2);
    assert_eq!(w.armour, 0);
    assert_eq!(w.arms.ammo[1], 0);
}

#[test]
fn a_cop_shouts_at_the_arrest_and_at_a_stolen_car() {
    use ppc_sim::audio::AudioEvent;
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..30, 5..30);
    let mut w = world(&b, south(15, 15));
    w.peds.clear();
    w.score.force_level(1);
    let (px, py, pl) = (i64::from(w.player.x), i64::from(w.player.y), w.player.layer);
    assert!(w.peds.spawn_cop(px + (4 << 16), py, pl, 192));
    let ci = w.peds.last.unwrap();
    w.peds.p[ci].arrest_wait = 0;
    w.peds.p[ci].exit_wait = 0;
    w.drain_audio();
    // A theft with a cop standing by: "hold it".
    w.score.crime(ppc_sim::score::crime::CARJACK);
    run(&mut w, Buttons::NONE, 1);
    let shouts = |w: &mut World| {
        w.drain_audio()
            .into_iter()
            .filter_map(|e| match e {
                AudioEvent::CopShout { kind, .. } => Some(kind),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert!(shouts(&mut w).contains(&0x13), "hold it, at the theft");
    // A shot: the other "hold it".
    w.score.crime(ppc_sim::score::crime::FIREARM);
    run(&mut w, Buttons::NONE, 1);
    assert!(shouts(&mut w).contains(&0x14), "hold it, at the shot");
    // The arrest on foot: "spread 'em".
    run(&mut w, Buttons::NONE, 5);
    assert!(shouts(&mut w).contains(&0x15), "spread 'em, at the arrest");
}

#[test]
fn wasted_card_respawns_at_hospital_and_last_life_is_game_over() {
    use ppc_formats::cmp::BlockPos;
    use ppc_sim::world::{BUST_TICKS, Card};
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..35, 5..35);
    let mut cmp = Cmp::parse(&b.build()).unwrap();
    cmp.locations[1][0] = BlockPos { x: 25, y: 25, z: 2 };
    let mut w = World::new(
        SimMap::new(cmp, WallTiles::gta(1)),
        vec![saloon()],
        SimView::GAME,
        south(10, 10),
    );
    w.lives = 2;
    w.hurt(100);
    w.step(press(Buttons::NONE));
    assert_eq!(w.card, Card::Wasted);
    assert_eq!(w.bust_timer, BUST_TICKS);
    assert_eq!(
        w.player_frame(),
        Some(ppc_sim::peds::frame::BODY),
        "wasted player lies as a body"
    );
    run(&mut w, Buttons::NONE, BUST_TICKS as u32);
    assert_eq!(w.card, Card::None);
    assert_eq!(w.lives, 1);
    assert_eq!(w.player.block(), (25, 25), "respawned at the hospital");
    assert_eq!(
        w.player_frame(),
        Some(ppc_sim::player::frames::STAND),
        "respawned player stands"
    );

    // Losing the last life triggers GAME OVER.
    w.hurt(100);
    w.step(press(Buttons::NONE));
    assert_eq!(w.card, Card::Wasted);
    assert_eq!(w.player_frame(), Some(ppc_sim::peds::frame::BODY));
    run(&mut w, Buttons::NONE, BUST_TICKS as u32);
    assert_eq!(w.lives, 0);
    assert!(w.game_over);
    assert_eq!(w.card, Card::GameOver);
    assert_eq!(w.player_frame(), Some(ppc_sim::peds::frame::BODY));
}

/// A street with a hospital and a police station, the player at (10,10).
fn card_world() -> World {
    use ppc_formats::cmp::BlockPos;
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..35, 5..35);
    let mut cmp = Cmp::parse(&b.build()).unwrap();
    cmp.locations[0][0] = BlockPos { x: 25, y: 10, z: 2 };
    cmp.locations[1][0] = BlockPos { x: 25, y: 25, z: 2 };
    let mut w = World::new(
        SimMap::new(cmp, WallTiles::gta(1)),
        vec![saloon()],
        SimView::GAME,
        south(10, 10),
    );
    w.peds.clear();
    w.drain_log();
    w
}

/// A policeman on foot `dx` px east of the player, ready at once.
fn cop_beside(w: &mut World, dx: i64) -> usize {
    let (px, py) = (i64::from(w.player.x), i64::from(w.player.y));
    assert!(w.peds.spawn_cop(px + (dx << 16), py, w.player.layer, 192));
    let i = w.peds.last.unwrap();
    w.peds.p[i].arrest_wait = 0;
    w.peds.p[i].exit_wait = 0;
    i
}

fn in_uniform(w: &World, i: usize) -> bool {
    w.peds.p[i].sprite_frame() >= ppc_sim::peds::frame::COP_SET
}

fn cop_gap(w: &World, i: usize) -> i64 {
    let p = &w.peds.p[i];
    ((p.x - i64::from(w.player.x)) >> 16)
        .abs()
        .max(((p.y - i64::from(w.player.y)) >> 16).abs())
}

#[test]
fn wasted_foot_cops_stay_cops_round_him_until_the_card_ends() {
    use ppc_sim::world::{BUST_TICKS, Card};
    let mut w = card_world();
    let cop = cop_beside(&mut w, 80);
    let fallen = cop_beside(&mut w, -40);
    w.peds.kill(fallen, None);
    assert!(w.peds.p[fallen].corpse && in_uniform(&w, fallen));
    let gap = cop_gap(&w, cop);

    w.hurt(100);
    w.step(press(Buttons::NONE));
    assert_eq!(w.card, Card::Wasted);
    // Not one tick of it turns him into a passer-by.
    for t in 1..BUST_TICKS {
        let p = &w.peds.p[cop];
        assert!(p.alive && p.cop, "tick {t}: the cop is still a cop");
        assert!(in_uniform(&w, cop), "tick {t}: and still in uniform");
        assert!(in_uniform(&w, fallen), "tick {t}: the dead cop too");
        w.step(press(Buttons::NONE));
    }
    assert!(cop_gap(&w, cop) < gap, "he comes up to the body");

    w.step(press(Buttons::NONE));
    assert_eq!(w.card, Card::None);
    assert_eq!(w.player.block(), (25, 25), "at the hospital");
    assert!(!w.peds.p[cop].alive, "the card's end takes the cop away");
    assert!(
        w.peds.p[fallen].alive && w.peds.p[fallen].corpse && in_uniform(&w, fallen),
        "the dead cop lies where he fell"
    );
}

#[test]
fn busted_foot_cops_hold_fire_and_stay_cops_until_the_card_ends() {
    use ppc_sim::world::{BUST_TICKS, Card};
    let mut w = card_world();
    let cop = cop_beside(&mut w, 48);
    w.busted();
    assert_eq!(w.card, Card::Busted);
    // A wanted level that would have them shoot and execute: not while
    // the card is up.
    w.score.force_level(4);
    let fired = w.weapons.stats.fired;
    for t in 1..BUST_TICKS {
        w.step(press(Buttons::NONE));
        assert!(w.peds.p[cop].alive && w.peds.p[cop].cop, "tick {t}");
        assert!(in_uniform(&w, cop), "tick {t}");
    }
    assert_eq!(
        w.weapons.stats.fired, fired,
        "no shot at him under the card"
    );

    w.step(press(Buttons::NONE));
    assert_eq!(w.card, Card::None);
    assert_eq!(w.player.block(), (25, 10), "at the police station");
    assert!(!w.peds.p[cop].alive, "the card's end takes the cop away");
}

#[test]
fn a_bribe_stands_the_foot_cops_down_in_their_uniforms() {
    use ppc_sim::pickups::{PickupState, kind};
    use ppc_sim::world::Card;
    let mut w = card_world();
    let cop = cop_beside(&mut w, 120);
    let fallen = cop_beside(&mut w, -40);
    w.peds.kill(fallen, None);
    w.score.force_level(2);
    w.drop_crate(0, 0, kind::BRIBE, 1);
    w.pickups.p[0].state = PickupState::Open;
    run(&mut w, Buttons::NONE, 1);
    assert_eq!(w.pickups.p[0].state, PickupState::Gone);
    assert_eq!(w.score.level, 0);

    let p = &w.peds.p[cop];
    assert!(p.alive && !p.corpse && !p.cop, "off the chase");
    assert!(in_uniform(&w, cop), "but still dressed as a policeman");
    assert!(
        w.peds.p[fallen].corpse && in_uniform(&w, fallen),
        "and a dead cop stays a dead cop"
    );
    run(&mut w, Buttons::NONE, 100);
    assert_eq!(w.card, Card::None, "nobody arrests him");
    assert_eq!(w.foot_arrest, 0);
    if w.peds.p[cop].alive {
        assert!(!w.peds.p[cop].cop && in_uniform(&w, cop));
    }
}

#[test]
fn wasted_while_entering_car_stays_visible_as_body() {
    use ppc_formats::cmp::BlockPos;
    use ppc_sim::peds;
    use ppc_sim::world::{BUST_TICKS, Card};

    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..35, 5..35);
    let mut cmp = Cmp::parse(&b.build()).unwrap();
    cmp.locations[1][0] = BlockPos { x: 25, y: 25, z: 2 };
    let mut w = World::new(
        SimMap::new(cmp, WallTiles::gta(1)),
        vec![saloon()],
        SimView::GAME,
        south(10, 10),
    );
    w.park(0, -16, 0, 128);
    w.step(press(Buttons::ENTER));
    assert!(matches!(w.doing, Doing::Entering(_)));

    w.hurt(100);
    w.step(press(Buttons::NONE));
    assert_eq!(w.card, Card::Wasted);
    assert!(matches!(w.doing, Doing::Entering(_)));
    assert_eq!(w.player_frame(), Some(peds::frame::BODY));

    run(&mut w, Buttons::NONE, BUST_TICKS as u32 - 1);
    assert_eq!(w.card, Card::Wasted);
    assert!(
        !matches!(w.doing, Doing::Driving),
        "wasted player must not finish climbing into car and vanish"
    );
    assert_eq!(w.player_frame(), Some(peds::frame::BODY));

    w.step(press(Buttons::NONE));
    assert_eq!(w.card, Card::None);
    assert_eq!(w.doing, Doing::OnFoot);
    assert_eq!(w.player.block(), (25, 25));
}

#[test]
fn car_burn_near_wall_ejects_onto_walkable_tile() {
    use ppc_formats::cmp::BlockPos;
    use ppc_sim::{cars, peds};

    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..35, 5..35);
    b.set(16, 15, 2, block(BUILDING));
    let mut cmp = Cmp::parse(&b.build()).unwrap();
    cmp.locations[1][0] = BlockPos { x: 25, y: 25, z: 2 };
    let mut w = World::new(
        SimMap::new(cmp, WallTiles::gta(1)),
        vec![saloon()],
        SimView::GAME,
        south(15, 15),
    );
    // Park near the east edge of block 15 facing north so the right flank (+12 px X)
    // falls inside the building at block 16.
    w.park(0, 10, 0, 0);
    w.step(press(Buttons::ENTER));
    run(&mut w, Buttons::NONE, 60);
    assert_eq!(w.doing, Doing::Driving);

    w.driven.as_mut().unwrap().veh.damage = cars::WRECKED;
    run(&mut w, Buttons::NONE, cars::FUSE as u32 + 2);
    assert_eq!(w.doing, Doing::OnFoot);
    let (bx, by) = w.player.block();
    assert!(
        w.map.walkable(bx, by, w.player.layer),
        "ejected player at ({bx},{by}) layer {} must land on a walkable block",
        w.player.layer
    );
    assert_eq!(w.player_frame(), Some(peds::frame::BODY));
}

#[test]
fn fire_key_latch_clears_across_wasted_until_released() {
    use ppc_formats::cmp::BlockPos;
    use ppc_sim::world::{BUST_TICKS, Card};

    // Live-city WASTED card + hospital respawn: holding FIRE continuously
    // through death and respawn stays disarmed until released and re-pressed.
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..35, 5..35);
    let mut cmp = Cmp::parse(&b.build()).unwrap();
    cmp.locations[1][0] = BlockPos { x: 25, y: 25, z: 2 };
    let mut w = World::new(
        SimMap::new(cmp, WallTiles::gta(1)),
        vec![saloon()],
        SimView::GAME,
        south(10, 10),
    );
    w.step(press(Buttons::FIRE));
    assert!(w.arms.fire_held);
    w.hurt(100);
    w.step(press(Buttons::FIRE));
    assert_eq!(w.card, Card::Wasted);
    assert!(!w.arms.fire_held);
    run(&mut w, Buttons::FIRE, BUST_TICKS as u32 + 5);
    assert_eq!(w.card, Card::None);
    assert_eq!(w.player.block(), (25, 25));
    assert!(!w.arms.fire_held);
    assert_eq!(w.arms.punch_left, 0);

    w.step(press(Buttons::NONE));
    w.step(press(Buttons::FIRE));
    assert!(w.arms.fire_held);
    assert!(w.arms.punch_left > 0);

    // Immediate (!live_city) respawn: same latch clearing until release.
    let mut b2 = CmpBuilder::new(1);
    street(&mut b2, 5..35, 5..35);
    let cmp2 = Cmp::parse(&b2.build()).unwrap();
    let mut w = World::with_map_cars(
        SimMap::new(cmp2, WallTiles::gta(1)),
        vec![saloon()],
        SimView::GAME,
        south(10, 10),
        false,
    );
    w.arms.give(1, 5);
    w.step(press(Buttons::FIRE));
    assert!(w.arms.fire_held);
    w.hurt(100);
    run(&mut w, Buttons::FIRE, 5);
    assert_eq!(w.player.block(), (10, 10));
    assert!(!w.arms.fire_held);
    assert_eq!(w.arms.punch_left, 0);

    w.step(press(Buttons::NONE));
    w.step(press(Buttons::FIRE));
    assert!(w.arms.fire_held);
    assert!(w.arms.punch_left > 0);
}

#[test]
fn ambulance_dispatches_and_medic_revives_dead_ped() {
    let mut b = CmpBuilder::new(1);
    let floor = Block {
        faces: [0, 0, 0, 0, 1],
        ..Block::default()
    };
    let mut road_s = block(ROAD);
    road_s.type_map |= 0x03; // N | S arrows
    for x in 10..25 {
        for y in 5..40 {
            b.set(x, y, 1, floor).set(x, y, 2, road_s);
        }
    }
    let cmp = Cmp::parse(&b.build()).unwrap();
    let amb_info = CarInfo {
        model: 5,
        ..saloon()
    };
    let mut w = World::new(
        SimMap::new(cmp, WallTiles::gta(1)),
        vec![saloon(), amb_info],
        SimView::GAME,
        south(15, 20),
    );
    w.peds.clear();
    w.kill_ped_decl(999);
    let dead_slot = w.peds.p.iter().position(|p| p.alive && p.corpse).unwrap();

    // Step so service scans the body and dispatches an ambulance.
    run(&mut w, Buttons::NONE, 5);
    assert_eq!(w.service.stat_amb_sent, 1);
    // Bring the ambulance within 2 blocks of the body so medics deploy.
    let ser = w.service.amb[0].car_serial;
    if let Some(c) = w.traffic.car_mut(ser) {
        c.x = w.peds.p[dead_slot].x;
        c.y = w.peds.p[dead_slot].y - (2 << 21);
        c.arrived = true;
    }
    run(&mut w, Buttons::NONE, 200);
    assert_eq!(w.service.stat_revived, 1);
    assert!(!w.peds.p[dead_slot].corpse, "ped was revived by the medic");
}

#[test]
fn fire_engine_dispatches_and_extinguishes_burning_wreck() {
    let mut b = CmpBuilder::new(1);
    let floor = Block {
        faces: [0, 0, 0, 0, 1],
        ..Block::default()
    };
    let mut road_s = block(ROAD);
    road_s.type_map |= 0x03;
    for x in 10..25 {
        for y in 5..40 {
            b.set(x, y, 1, floor).set(x, y, 2, road_s);
        }
    }
    let cmp = Cmp::parse(&b.build()).unwrap();
    let fire_info = CarInfo {
        model: 42,
        ..saloon()
    };
    let mut w = World::new(
        SimMap::new(cmp, WallTiles::gta(1)),
        vec![saloon(), fire_info],
        SimView::GAME,
        south(15, 20),
    );
    w.traffic.clear();
    w.wreck_car_decl(999);
    run(&mut w, Buttons::NONE, 10);
    assert_eq!(w.service.stat_fire_sent, 1);
    let ser = w.service.eng[0].car_serial;
    let (fx, fy) = (w.service.eng[0].fire_x, w.service.eng[0].fire_y);
    if let Some(c) = w.traffic.car_mut(ser) {
        c.x = fx;
        c.y = fy - (2 << 21);
        c.arrived = true;
    }
    run(&mut w, Buttons::NONE, 120);
    assert!(
        w.service.stat_fires_out >= 1,
        "fire engine extinguished the fire"
    );
}

#[test]
fn spray_shop_and_bomb_shop_respray_and_rig_car_bomb() {
    use ppc_sim::world::{BombShop, SprayShop};
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.sprays.push(SprayShop {
        line: 1,
        bx: 15,
        by: 15,
        color: 3,
        used: false,
    });
    w.bombshops.push(BombShop {
        line: 2,
        bx: 15,
        by: 15,
        used: false,
    });
    w.score.score = 10_000;
    w.score.force_level(2);
    w.cars[0].remap8[2] = 1;
    w.put_in_car(0, 15, 15, 128);
    w.driven.as_mut().unwrap().mission = true;
    w.damage_car(45);

    run(&mut w, Buttons::NONE, 4);
    assert_eq!(w.driven.as_ref().unwrap().veh.damage, 0);
    assert_eq!(w.driven.as_ref().unwrap().veh.remap, Some(3));
    assert_eq!(w.score.level, 0);
    assert_eq!(w.score.score, 2_980);
    assert_eq!(w.bombs[0].kind, 1);

    // Arm the bomb with FIRE while driving, get out, and let the 250-tick fuse blow it up.
    run(&mut w, Buttons::FIRE, 2);
    assert_eq!(w.bombs[0].kind, 2);
    assert!(w.bombs[0].fuse > 0);
    run(&mut w, Buttons::NONE, 260);
    assert_eq!(w.bombs[0].kind, 0);
    assert!(log_has(&mut w, "car: bomb detonated"));
}

/// A parked mission car 189 at (12,15), and the player on foot at (8,12).
fn setbomb_world(cmds: &str) -> World {
    let text = format!(
        "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         189 (12,15,4) FUTURECAR 0 256\n2 1 (8,12,4) PLAYER 1 256\n-1\n\
         10 PARKED_ON 189 0 0 0 0\n{cmds}-1\n"
    );
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(8, 12));
    w.traffic.clear();
    w.load_section(section);
    assert!(w.start_mission());
    w.drain_log();
    w
}

#[test]
fn setbomb_2_blows_the_parked_car_up_five_seconds_on_and_pays_nobody() {
    // [202]'s booby-trapped cars: `2902 SETBOMB 295 -1 -1 2 0`, whose
    // fuse is AmiGTA1's 0x7d ticks at 25 Hz. A script's bomb is not the
    // player's doing, so the car's blast pays him nothing.
    let mut w = setbomb_world("11 SETBOMB 189 -1 -1 2 0\n");
    let mut ticks = 0;
    while !log_has(&mut w, "car: bomb kind 2 fitted") {
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(ticks < 50, "SETBOMB never ran");
    }
    let serial = w.bombs[0].serial;
    assert!(w.traffic.live().any(|c| c.serial == serial && c.mission));
    assert!(w.bombs[0].script);
    run(&mut w, Buttons::NONE, 240);
    assert!(!log_has(&mut w, "car: bomb detonated"), "not yet");
    let before = w.weapons.stats.blasts;
    run(&mut w, Buttons::NONE, 20);
    assert!(log_has(&mut w, "car: bomb detonated in fleet car"));
    assert_eq!(w.bombs[0].kind, 0);
    run(&mut w, Buttons::NONE, 200);
    assert_eq!(w.weapons.stats.blasts - before, 5, "the bomb's five blasts");
    assert_eq!(w.score.score, 0, "nobody is paid for it");
}

#[test]
fn setbomb_0_disarms_the_ticking_bomb_and_pays_p5() {
    // [1]'s `3570 SETBOMB 297 0 0 0 20000`: disarmed, and it pays.
    let mut w = setbomb_world(
        "11 SETBOMB 189 0 0 2 0\n12 SURVIVE 0 0 0 50 0\n\
         13 SETBOMB 189 0 0 0 20000\n14 DONOWT 0 0 0 0 0\n",
    );
    run(&mut w, Buttons::NONE, 400);
    assert!(log_has(&mut w, "car: bomb in"));
    assert!(!log_has(&mut w, "car: bomb detonated"));
    assert!(w.bombs.iter().all(|b| b.kind == 0));
    assert_eq!(w.score.score, 20_000);
}

#[test]
fn setbomb_arms_the_driven_car_from_no_damage_and_6_goes_off_as_he_slows() {
    // [1]'s `1160 SETBOMB 230 0 0 6 0`: the speed bomb is armed at once,
    // and goes off when the car he drives is slow. Arming zeroes the car's
    // damage (AmiGTA1's `script_setbomb`), so a type 4 starts clean.
    use ppc_sim::script_world::ScriptWorld;
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.put_in_car(0, 15, 15, 128);
    let serial = 7;
    w.driven.as_mut().unwrap().serial = serial;
    w.damage_car(8);
    w.car_setbomb(serial, 4);
    assert_eq!(w.driven.as_ref().unwrap().veh.damage, 0);
    assert_eq!((w.bombs[0].serial, w.bombs[0].kind), (serial, 4));
    w.damage_car(8);
    run(&mut w, Buttons::NONE, 4);
    assert_eq!(w.bombs[0].kind, 4, "8 is not above 10");

    // The same slot takes the new kind; standing still, a 6 goes off.
    w.car_setbomb(serial, 6);
    assert_eq!(w.driven.as_ref().unwrap().veh.damage, 0);
    assert_eq!(w.bombs.iter().filter(|b| b.kind != 0).count(), 1);
    run(&mut w, Buttons::NONE, 4);
    assert_eq!(w.bombs[0].kind, 0);
    assert!(log_has(&mut w, "car: bomb detonated in driven car"));
}

#[test]
fn armedmess_and_disarmmess_put_the_bomb_texts_on_the_big_card() {
    use ppc_sim::hud::{HudEvent, HudText};
    let mut w = setbomb_world("11 ARMEDMESS 0 0 0 0 0\n12 DISARMMESS 0 0 0 0 0\n");
    run(&mut w, Buttons::NONE, 20);
    let bigs: Vec<HudText> = w
        .drain_hud()
        .into_iter()
        .filter_map(|e| match e {
            HudEvent::Big { text } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(
        bigs,
        vec![HudText::key("bomb_on"), HudText::key("bomb_off")]
    );
}

#[test]
fn spray_shop_charges_for_plates_and_preserves_state_on_refusal() {
    use ppc_sim::world::SprayShop;
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.sprays.push(SprayShop {
        bx: 15,
        by: 15,
        color: 3,
        ..SprayShop::default()
    });
    w.cars[0].value[0] = 4;
    w.cars[0].remap8[2] = 1;
    w.score.score = 8_159;
    w.score.force_level(4);
    w.put_in_car(0, 14, 15, 128);

    run(&mut w, Buttons::NONE, 4);
    assert!(!log_has(&mut w, "no_respray"));
    w.put_in_car(0, 15, 15, 128);
    w.damage_car(2);
    run(&mut w, Buttons::NONE, 4);
    assert!(log_has(&mut w, "no_respray"));
    assert_eq!(w.score.score, 8_159);
    assert_eq!(w.score.level, 4);
    assert_eq!(w.driven.as_ref().unwrap().veh.damage, 2);
    run(&mut w, Buttons::NONE, 4);
    assert!(!log_has(&mut w, "no_respray"));

    w.put_in_car(0, 14, 15, 128);
    run(&mut w, Buttons::NONE, 4);
    w.score.score += 1;
    w.put_in_car(0, 15, 15, 128);
    w.damage_car(2);
    run(&mut w, Buttons::NONE, 4);
    assert!(log_has(&mut w, "clean_done"));
    assert_eq!(w.score.score, 0);
    assert_eq!(w.score.level, 0);
    assert_eq!(w.driven.as_ref().unwrap().veh.damage, 0);
    assert_eq!(w.driven.as_ref().unwrap().veh.remap, None);
}

#[test]
fn bomb_shop_refuses_special_vehicles_and_insufficient_score() {
    use ppc_sim::world::BombShop;
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    for bx in [15, 19] {
        w.bombshops.push(BombShop {
            bx,
            by: 15,
            ..BombShop::default()
        });
    }
    w.bomb_cost = 1_000;

    for (model, score, key) in [
        (5, 2_000, "no_emerg_respray"),
        (37, 0, "no_tank_respray"),
        (47, 2_000, "no_modelcar_respray"),
        (0, 999, "no_respray"),
    ] {
        w.cars[0].model = model;
        w.score.score = score;
        w.put_in_car(0, 15, 15, 128);
        w.damage_car(5);
        run(&mut w, Buttons::NONE, 4);
        assert!(log_has(&mut w, key));
        assert_eq!(w.score.score, score);
        assert_eq!(w.driven.as_ref().unwrap().veh.damage, 5);
        assert!(w.bombs.iter().all(|bomb| bomb.kind == 0));
        w.put_in_car(0, 14, 15, 128);
        run(&mut w, Buttons::NONE, 4);
    }

    w.cars[0].model = 4;
    w.score.score = 1_000;
    w.put_in_car(0, 15, 15, 128);
    run(&mut w, Buttons::NONE, 4);
    assert_eq!(w.score.score, 0);
    assert_eq!(w.bombs[0].kind, 1);

    w.score.score = 1_000;
    w.driven.as_mut().unwrap().veh.ox += 4 << 21;
    run(&mut w, Buttons::NONE, 4);
    assert_eq!(w.score.score, 1_000);
    assert_eq!(w.bombs.iter().filter(|bomb| bomb.kind != 0).count(), 1);
}

#[test]
fn type_4_bomb_needs_damage_above_ten_and_goes_off_as_five_blasts() {
    use ppc_sim::world::CarBomb;
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.put_in_car(0, 15, 15, 128);
    let serial = 7;
    w.driven.as_mut().unwrap().serial = serial;
    w.bombs[0] = CarBomb {
        serial,
        kind: 4,
        fuse: 0,
        script: false,
    };

    // Ten is not enough (`GTA8.EXE` tests `car+0xf7 > 10`).
    w.damage_car(10);
    run(&mut w, Buttons::NONE, 4);
    assert_eq!(w.bombs[0].kind, 4);
    assert!(!log_has(&mut w, "car: bomb detonated"));

    // Eleven sets it off, and the write-off blows up as the bomb's five
    // blasts (four corners, then the centre), not as a wreck's.
    w.damage_car(1);
    let before = w.weapons.stats.blasts;
    run(&mut w, Buttons::NONE, 4);
    assert_eq!(w.bombs[0].kind, 0);
    assert!(log_has(&mut w, "car: bomb detonated"));
    run(&mut w, Buttons::NONE, 200);
    assert_eq!(w.weapons.stats.blasts - before, 5);
}

#[test]
fn a_car_blowing_up_pays_only_when_the_player_caused_it() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.traffic.clear();
    w.park(0, 0, 100, 0);
    w.park(0, 0, -100, 0);
    let n = w.traffic.n;
    assert!(n >= 2, "two parked cars");
    for (i, mine) in [(n - 2, false), (n - 1, true)] {
        let c = &mut w.traffic.cars[i];
        c.damage = ppc_sim::cars::WRECKED;
        c.fuse = 1;
        c.player_kill = mine;
    }
    let before = w.score.score;
    run(&mut w, Buttons::NONE, 5);
    // One wreck was his, the other somebody else's: 100 points, not 200.
    assert_eq!(w.score.score - before, 100);
}

#[test]
fn a_wreck_pays_only_within_seven_blocks_of_the_player() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..35, 5..35);
    let mut w = world(&b, south(20, 20));
    w.traffic.clear();
    w.peds.clear();
    // His own wrecks, 7 blocks off and 8 (`tank_chain`: the chain paid up
    // to the car at 7 blocks, not the one at 8), far apart in time.
    for (blocks, pays) in [(7, 100), (8, 0)] {
        w.park(0, 0, -32 * blocks, 0);
        let c = &mut w.traffic.cars[w.traffic.n - 1];
        c.damage = ppc_sim::cars::WRECKED;
        c.player_kill = true;
        let before = w.score.score;
        run(&mut w, Buttons::NONE, 60);
        assert!(w.traffic.cars[w.traffic.n - 1].wrecked, "{blocks} blocks");
        assert_eq!(w.score.score - before, pays, "{blocks} blocks");
    }
}

/// A street with car 0 made the tank, and him in it at (15,30) facing
/// north, nobody else about.
fn in_tank() -> World {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..35, 5..45);
    let mut w = world(&b, south(15, 30));
    w.peds.clear();
    w.traffic.clear();
    w.cars[0].model = ppc_sim::vehicle::TANK_MODEL;
    w.put_in_car(0, 15, 30, 0);
    w.drain_log();
    w
}

#[test]
fn the_tank_fires_only_in_a_frenzy_a_shell_every_24_frames() {
    let mut w = in_tank();
    run(&mut w, Buttons::FIRE, 100);
    assert_eq!(w.weapons.stats.fired, 0, "no frenzy, no cannon");
    w.start_frenzy();
    assert_eq!(w.cannon.shells, ppc_sim::weapons::SHELLS);
    run(&mut w, Buttons::NONE, 2);
    // Held for 140 ticks, 70 game frames (3.0 s): shells on frames 0, 24 and 48.
    run(&mut w, Buttons::FIRE, 140);
    assert_eq!(w.weapons.stats.fired, 3);
    assert_eq!(w.cannon.shells, ppc_sim::weapons::SHELLS - 3);
    // The last shell, then nothing.
    w.cannon.shells = 1;
    run(&mut w, Buttons::FIRE, 140);
    assert_eq!(w.weapons.stats.fired, 4);
    assert_eq!(w.cannon.shells, 0);
}

#[test]
fn a_shell_leaves_the_muzzle_and_speeds_up_by_three_to_seventeen() {
    use ppc_sim::weapons::{Kind, MUZZLE_PX};
    let mut w = in_tank();
    w.start_frenzy();
    let y0 = w.driven.as_ref().unwrap().veh.oy;
    let mut ys = Vec::new();
    for _ in 0..30 {
        w.step(press(Buttons::FIRE));
        if let Some(s) = w
            .weapons
            .shots
            .iter()
            .find(|s| s.alive && s.kind == Kind::Shell)
            && ys.last() != Some(&s.y)
        {
            ys.push(s.y);
        }
    }
    // Spawned at the muzzle and flown its first step, 7 half-px, at once.
    assert_eq!(ys[0], y0 - (MUZZLE_PX << 16) - (7 << 15));
    let moves: Vec<i64> = ys.windows(2).map(|p| (p[0] - p[1]) >> 15).collect();
    assert_eq!(moves[..6], [10, 13, 16, 17, 17, 17], "{moves:?}");
}

#[test]
fn tab_with_left_or_right_turns_the_turret_eight_a_frame_and_not_the_hull() {
    let mut w = in_tank();
    let hull = w.driven.as_ref().unwrap().veh.angle();
    // 14 ticks are 7 game frames: 56 clockwise, and the hull stays put.
    run(&mut w, Buttons::SPECIAL.with(Buttons::RIGHT, true), 14);
    let d = w.driven.as_ref().unwrap();
    assert_eq!(d.turret, 56);
    assert_eq!(d.veh.angle(), hull);
    // Back the other way, past ahead: 28 ticks are 14 game frames.
    run(&mut w, Buttons::SPECIAL.with(Buttons::LEFT, true), 28);
    let d = w.driven.as_ref().unwrap();
    assert_eq!(d.turret, (56 - 14 * 8) & 255);
    assert_eq!(d.veh.angle(), hull);
    // A shell goes where the turret points, not the hull.
    w.start_frenzy();
    run(&mut w, Buttons::FIRE, 3);
    assert!(log_has(
        &mut w,
        &format!("shell fired at angle {}", (56 - 14 * 8) & 255)
    ));
}

#[test]
fn a_shot_car_blows_up_a_frame_later_and_one_in_its_blast_ten_frames_after() {
    let mut w = in_tank();
    // The target 3 blocks ahead; a second car beside and beyond it, inside
    // the target's blast but not the shell's own burst on its tail.
    w.park(0, 0, -96, 0);
    w.park(0, 32, -124, 0);
    let (a, b) = (w.traffic.n - 2, w.traffic.n - 1);
    w.start_frenzy();
    w.drain_log();
    let before = w.score.score;
    let (mut burst, mut up_a, mut up_b) = (None, None, None);
    for t in 0..120 {
        w.step(press(if t < 3 { Buttons::FIRE } else { Buttons::NONE }));
        if burst.is_none() && log_has(&mut w, "shell burst on car") {
            burst = Some(t);
        }
        if up_a.is_none() && w.traffic.cars[a].wrecked {
            up_a = Some(t);
        }
        if up_b.is_none() && w.traffic.cars[b].wrecked {
            up_b = Some(t);
        }
    }
    let (burst, up_a, up_b) = (burst.unwrap(), up_a.unwrap(), up_b.unwrap());
    // One game frame is exactly 2 ticks; ten are 20.
    assert_eq!(up_a - burst, 2, "{burst} -> {up_a}");
    assert_eq!(up_b - up_a, 20, "{up_a} -> {up_b}");
    // The hit pays nothing of its own; the two wrecks 100, then 200.
    assert_eq!(w.score.score - before, 300);
}

/// The tank drives straight through a bus and a car: each it touches is
/// written off, blows up on the next game frame and pays as his wreck, and
/// nothing stops, pushes or dents it (`GTA8.EXE`, the owner's play).
#[test]
fn the_tank_writes_off_every_car_it_touches_and_drives_on() {
    let mut w = in_tank();
    w.cars.push(saloon());
    // A bus across the road 3 blocks ahead, and a saloon 4 blocks past it,
    // out of the bus's blast.
    w.park(1, 0, -96, 64);
    w.park(2, 0, -224, 64);
    let (bus, car) = (w.traffic.n - 2, w.traffic.n - 1);
    w.drain_log();
    let before = w.score.score;
    let (mut crushed, mut up) = (Vec::new(), [None, None]);
    let mut speeds = Vec::new();
    // Through both, and stopped short of the wall at the street's end.
    for t in 0..90u32 {
        w.step(press(Buttons::UP));
        let v = &w.driven.as_ref().expect("wasted in the tank").veh;
        speeds.push(v.vx.abs() + v.vy.abs());
        if w.drain_log()
            .iter()
            .any(|l| l.text.contains("car: the tank crushed 1"))
        {
            crushed.push(t);
        }
        for (k, i) in [bus, car].into_iter().enumerate() {
            if up[k].is_none() && w.traffic.cars[i].wrecked {
                up[k] = Some(t);
            }
        }
    }
    assert_eq!(crushed.len(), 2, "one crush a car: {crushed:?}");
    for (k, at) in crushed.iter().enumerate() {
        let gone = up[k].expect("never blew up");
        // On the first game frame from the touch: the same tick if it is
        // one (the sweep comes after the drive), else within 3 ticks.
        assert!((0..=3).contains(&(gone - at)), "{at} -> {gone}");
    }
    let d = w.driven.as_ref().expect("still in the tank");
    assert_eq!(d.veh.damage, 0, "the tank took no dent");
    // The blasts against it did him no harm.
    assert_eq!(w.health, 100);
    let y = d.veh.oy >> 16;
    assert!(
        y < (w.traffic.cars[car].y >> 16) - 64,
        "drove on through the wrecks: at {y}"
    );
    // Not slowed by either: no more than the engine cut's dither at the
    // top speed over the tick it touched.
    for &t in &crushed {
        let (was, now) = (speeds[t as usize - 1], speeds[t as usize + 2]);
        assert!(now * 10 >= was * 9, "slowed at {t}: {was} -> {now}");
    }
    // Each pays as his wreck, the second doubled in the same streak.
    assert_eq!(w.score.score - before, 300);
}

/// The tank runs over the people in its way (`GTA8.EXE`, the owner's
/// play). Slow as it is, it is past the speed a car needs to kill within a
/// few ticks of pulling away, so the car's rule gives it.
#[test]
fn the_tank_runs_people_over() {
    let mut w = in_tank();
    let (x, y) = (w.player.x as i64, w.player.y as i64);
    assert!(w.peds.drop_ped(x, y - (60 << 16), 2, 128, -1, 0));
    w.drain_log();
    let mut ran_over = false;
    for _ in 0..100 {
        w.step(press(Buttons::UP));
        if log_has(&mut w, "car: ran over 1") {
            ran_over = true;
            break;
        }
    }
    assert!(ran_over, "the man in its path lived");
    assert!(w.peds.p.iter().any(|p| p.corpse));
}

/// A rocket writes off a tank as it does any car (ours: `GTA8.EXE` makes
/// the tank vanish and then stops with `ADDING TWICE`, a crash not copied).
#[test]
fn a_rocket_writes_off_a_tank_like_any_car() {
    use ppc_sim::weapons::weapon;
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..35, 5..45);
    let mut w = world(&b, south(15, 15));
    w.peds.clear();
    w.traffic.clear();
    w.cars[0].model = ppc_sim::vehicle::TANK_MODEL;
    w.park(0, 0, 64, 64);
    let tank = w.traffic.n - 1;
    w.give_weapon(weapon::ROCKET as i32, 1);
    w.drain_log();
    for t in 0..80 {
        w.step(press(if t == 0 { Buttons::FIRE } else { Buttons::NONE }));
    }
    assert!(w.traffic.cars[tank].wrecked, "the tank stood the rocket");
}

#[test]
fn the_tenth_punch_that_lands_is_countered_and_puts_the_player_down_two_seconds() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.peds.clear();
    let mut counter_at = None;
    for n in 1..=12 {
        // A fresh man walking up to him, 16 px ahead, so that he is in the
        // fist's box when the blow lands eight ticks on; then time to
        // get up again.
        w.drop_ped(0, 16, 0);
        run(&mut w, Buttons::FIRE, 30);
        run(&mut w, Buttons::NONE, 130);
        if log_has(&mut w, "punched back") && counter_at.is_none() {
            counter_at = Some(n);
        }
    }
    assert_eq!(counter_at, Some(10), "tenth contact hits back");
    // The wheel starts again: the eleventh and twelfth blows land.
    assert!(
        w.peds.stats.punched >= 11,
        "punched {}",
        w.peds.stats.punched
    );
}

/// `IS_PED_STUNNED`'s test: a man punched down counts once he lies on the
/// ground, not while he falls, and no longer once he is up again.
#[test]
fn a_punched_man_is_stunned_while_he_lies_on_the_ground() {
    use ppc_sim::script_world::ScriptWorld;
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.peds.clear();
    // A mission man (only they carry a serial), standing in the fist's
    // box four px ahead of him.
    let (px, py, layer) = (i64::from(w.player.x), i64::from(w.player.y), w.player.layer);
    let serial = w
        .peds
        .spawn_mission(px, py + (4 << 16), layer, 128)
        .unwrap();
    assert!(!ScriptWorld::ped_stunned(&w, serial), "he stands");
    let (mut fell, mut lay, mut rose) = (false, None, None);
    for t in 0..400 {
        w.step(press(if t < 30 { Buttons::FIRE } else { Buttons::NONE }));
        let p = w.peds.p.iter().find(|p| p.serial == serial).unwrap();
        let stunned = ScriptWorld::ped_stunned(&w, serial);
        if p.fall > 0 {
            fell = true;
            assert!(!stunned, "falling is not yet down (tick {t})");
        }
        if stunned && lay.is_none() {
            lay = Some(t);
        }
        if lay.is_some() && !stunned && rose.is_none() {
            rose = Some(t);
            assert!(p.alive && p.down == 0, "up and about");
        }
    }
    assert!(fell, "the punch never landed");
    let (lay, rose) = (lay.expect("never down"), rose.expect("never up"));
    assert_eq!(rose - lay, 80, "lies the punch's 80 ticks");
}

#[test]
fn friendly_fire_groups_and_gouranga_bonus() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..30);
    let mut w = world(&b, south(15, 10));
    w.peds.clear();

    // Two cops in a line: a shot owned by cop 0 cannot hit cop 1.
    let (px, py, pl) = (i64::from(w.player.x), i64::from(w.player.y), w.player.layer);
    assert!(w.peds.spawn_cop(px, py + (10 << 16), pl, 128));
    let c0 = w.peds.last.unwrap();
    assert!(w.peds.spawn_cop(px, py + (16 << 16), pl, 128));
    let c1 = w.peds.last.unwrap();
    assert_eq!(
        w.peds
            .hit_segment(px, py + (10 << 16), 128, 20, 2, pl, Some(c0), true),
        None,
        "cops do not hit other cops"
    );
    assert_eq!(
        w.peds
            .hit_segment(px, py + (10 << 16), 128, 20, 2, pl, None, true),
        Some(c0),
        "player shots still hit cops"
    );
    let _ = c1;

    // GOURANGA! is the 7th Hare Krishna in a streak (GTA8.EXE), not any 4
    // people: 4 passers-by run over pay none.
    w.peds.clear();
    w.put_in_car(0, 15, 8, 128);
    run(&mut w, Buttons::UP, 60);
    let v = w.driven.as_ref().unwrap().veh.clone();
    for k in 0..4 {
        w.peds
            .drop_ped(v.ox, v.oy + ((36 + k * 4) << 16), 2, 0, -1, 0);
    }
    run(&mut w, Buttons::UP, 25);
    let log = w.drain_log();
    assert!(log.iter().any(|l| l.text.contains("car: ran over")));
    assert!(!log.iter().any(|l| l.text.contains("GOURANGA")));
}

#[test]
fn a_hare_krishna_line_run_over_pays_25000_with_gouranga() {
    use ppc_sim::peds::KRISHNA_REMAP;
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..30);
    let mut w = world(&b, south(15, 10));
    w.peds.clear();
    w.put_in_car(0, 15, 8, 128);
    run(&mut w, Buttons::UP, 60);
    let v = w.driven.as_ref().unwrap().veh.clone();
    assert_eq!(w.score.score, 0);
    let leader = w.peds.spawn_line(v.ox, v.oy + (40 << 16), 2, 0).unwrap();
    assert_eq!(w.peds.leader, Some(leader));
    let line: Vec<_> = w.peds.p.iter().filter(|p| p.in_line()).collect();
    assert_eq!(line.len(), 7);
    assert!(line.iter().all(|p| p.remap == KRISHNA_REMAP));
    assert!(
        w.peds.spawn_line(v.ox, v.oy, 2, 0).is_none(),
        "one line at a time"
    );
    run(&mut w, Buttons::UP, 30);
    let log = w.drain_log();
    let said = |t: &str| log.iter().any(|l| l.text.contains(t));
    assert!(said("score: GOURANGA! +12300"), "{log:#?}");
    assert!(said("the line scatters"));
    // 100, 200, 400 … 6400, and 12,300 more.
    assert_eq!(w.score.score, 25_000);
    assert_eq!((w.peds.leader, w.peds.made), (None, 0));
}

/// A walled plaza of pavement 14..27 square in a sea of road: the crowd's
/// spawn points, a view's width away, all fall on the road.
fn plaza() -> CmpBuilder {
    let mut b = CmpBuilder::new(1);
    let floor = Block {
        faces: [0, 0, 0, 0, 1],
        ..Block::default()
    };
    for x in 0..60 {
        for y in 0..60 {
            let kind = if (14..27).contains(&x) && (14..27).contains(&y) {
                PAVEMENT
            } else {
                ROAD
            };
            b.set(x, y, 1, floor).set(x, y, 2, block(kind));
        }
    }
    b
}

#[test]
fn the_hundredth_passer_by_starts_a_hare_krishna_line() {
    use ppc_sim::peds::{KRISHNA_REMAP, line, mode};
    use ppc_sim::score::kind;
    let mut w = world(&pavements(), south(20, 25));
    w.peds.made = 98;
    let made = (0..300).find(|_| {
        w.step(TickInput::default());
        w.peds.leader.is_some()
    });
    assert!(made.is_some(), "no line by the 100th");
    let l = w.peds.leader.unwrap();
    assert_eq!(w.peds.made, 100);
    // One chain, each after the one made before him, back to the leader.
    let members: Vec<usize> = (0..w.peds.p.len())
        .filter(|&i| w.peds.p[i].in_line())
        .collect();
    assert_eq!(members.len(), 7);
    for &i in &members {
        let p = &w.peds.p[i];
        assert_eq!(p.remap, KRISHNA_REMAP);
        assert_eq!(p.score_kind(), kind::KRISHNA);
        let mut at = i;
        for _ in 0..7 {
            if at == l {
                break;
            }
            at = w.peds.p[at].ahead as usize;
        }
        assert_eq!(at, l, "follower {i} is not in the leader's chain");
    }
    // No second line while he lives, and the line is never let go.
    run(&mut w, Buttons::NONE, 400);
    assert_eq!(w.peds.leader, Some(l));
    assert!(w.peds.made > 100);
    let line_now = w.peds.p.iter().filter(|p| p.in_line()).count();
    assert_eq!(line_now, 7);
    // With the leader dead the rest scatter, still Krishnas, and the count
    // starts again.
    w.peds.kill(l, None);
    w.step(TickInput::default());
    assert_eq!(w.peds.leader, None);
    assert!(w.peds.made < 5);
    let scattered: Vec<_> = w
        .peds
        .p
        .iter()
        .filter(|p| p.alive && p.line == line::LEADERLESS)
        .collect();
    assert_eq!(scattered.len(), 6);
    assert!(scattered.iter().all(|p| p.mode == mode::FLEE));
    assert!(scattered.iter().all(|p| p.score_kind() == kind::KRISHNA));
}

/// A staircase of pavement one block wide in a sea of road, turning every
/// three blocks, right and left in turn (the `corners` arena's): from
/// (10,10) east, south, east … to (22,19).
fn staircase() -> CmpBuilder {
    let mut b = CmpBuilder::new(1);
    let floor = Block {
        faces: [0, 0, 0, 0, 1],
        ..Block::default()
    };
    for x in 0..70 {
        for y in 0..70 {
            b.set(x, y, 1, floor).set(x, y, 2, block(ROAD));
        }
    }
    for k in 0..4u8 {
        let (x0, y0) = (10 + 3 * k, 10 + 3 * k);
        for d in 0..=3 {
            b.set(x0 + d, y0, 2, block(PAVEMENT));
            if k < 3 {
                b.set(x0 + 3, y0 + d, 2, block(PAVEMENT));
            }
        }
    }
    b
}

#[test]
fn a_hare_krishna_line_keeps_to_its_leaders_path() {
    // Player outside the staircase's view box (y in 20..=36 is all road, so no
    // ambient peds spawn on the path) yet within KRISHNA_RETIRE_MARGIN so the
    // line stays alive for the whole 3,000-tick walk test.
    let mut w = world(&staircase(), south(28, 28));
    w.peds.clear();
    let at = |b: i64| (b * 32 + 16) << 16;
    let l = w.peds.spawn_line(at(11), at(10), 2, 64).unwrap();
    let mut worst_gap = 0;
    // Every block the leader has stood on: the followers go nowhere else
    // (the owner's K9: no corner cut, on the road or into a building).
    let mut trail = std::collections::BTreeSet::new();
    let mut corners = 0;
    let mut heading = w.peds.p[l].angle & !63;
    for t in 0..3000 {
        w.step(TickInput::default());
        assert_eq!(w.peds.leader, Some(l), "the leader was lost at tick {t}");
        let q = &w.peds.p[l];
        trail.insert((q.x >> 21, q.y >> 21));
        let h = (q.angle + 32) & 255 & !63;
        if h != heading {
            corners += 1;
            heading = h;
        }
        for (i, p) in w.peds.p.iter().enumerate() {
            if !p.in_line() || p.line != ppc_sim::peds::line::FOLLOWER {
                continue;
            }
            assert!(
                trail.contains(&(p.x >> 21, p.y >> 21)),
                "Krishna {i} at ({},{}) on a block the leader never stood on, tick {t}",
                p.x >> 16,
                p.y >> 16
            );
            if t > 100 && p.ahead >= 0 {
                let a = &w.peds.p[p.ahead as usize];
                let gap = ((a.x - p.x) >> 16).abs().max(((a.y - p.y) >> 16).abs());
                worst_gap = worst_gap.max(gap);
            }
        }
    }
    // Round a good few of the corners, and nobody left behind.
    assert!(
        trail.len() >= 10 && corners >= 4,
        "the leader turned {corners} times on {trail:?}"
    );
    assert_eq!(w.peds.p.iter().filter(|p| p.in_line()).count(), 7);
    assert!(worst_gap <= 24, "a follower fell {worst_gap} px behind");
}

#[test]
fn the_krishna_leader_follows_the_player_who_stands_by_him() {
    let mut w = world(&plaza(), south(20, 20));
    w.peds.clear();
    let at = |b: i64| (b * 32 + 16) << 16;
    let l = w.peds.spawn_line(at(17), at(17), 2, 64).unwrap();
    run(&mut w, Buttons::NONE, 120);
    assert!(!w.peds.p[l].on_player);
    // The player steps up to him, nearer than the first behind him.
    let p = w.peds.p[l];
    w.player.x = (p.x + (5 << 16)) as i32;
    w.player.y = p.y as i32;
    w.player.layer = p.layer;
    w.step(TickInput::default());
    assert!(
        w.peds.p[l].on_player,
        "the leader did not take up after him"
    );
    assert!(log_has(&mut w, "follows the player"));
    // He walks off; the leader keeps up.
    w.player.x += 3 << 21;
    run(&mut w, Buttons::NONE, 200);
    let p = w.peds.p[l];
    let d = ((i64::from(w.player.x) - p.x) >> 16)
        .abs()
        .max(((i64::from(w.player.y) - p.y) >> 16).abs());
    assert!(d <= 16, "the leader is {d} px off");
    // Into a car: he lets the player go.
    w.put_in_car(0, 22, 22, 0);
    run(&mut w, Buttons::NONE, 2);
    assert!(!w.peds.p[l].on_player);
    assert!(log_has(&mut w, "lets the player go"));
}

#[test]
fn weapon_fire_rates_projectile_speed_and_splat_lifetime_match_original() {
    use ppc_sim::weapons::weapon;

    let open = || {
        let mut b = CmpBuilder::new(1);
        street(&mut b, 5..45, 5..45);
        let mut w = world(&b, south(10, 10));
        w.peds.clear();
        w.traffic.clear();
        w
    };

    // Pistol: 7 shots over 140 ticks (3.0 s = 70 weapon steps at 23.333 Hz);
    // bullet travels 7.5 wpx per weapon step and expires after 20 weapon steps (38..40 ticks).
    let mut w = open();
    w.give_weapon(weapon::PISTOL as i32, 20);
    let mut positions = Vec::new();
    let mut bullet_alive_ticks = 0u32;
    let mut bullet_done = false;
    for t in 0..140 {
        w.step(press(Buttons::FIRE));
        if w.weapons.stats.fired >= 1 && !bullet_done {
            if w.weapons.shots[0].alive {
                bullet_alive_ticks += 1;
                positions.push((t, w.weapons.shots[0].y));
            } else {
                bullet_done = true;
            }
        }
    }
    assert_eq!(w.arms.ammo[weapon::PISTOL], 13);
    assert_eq!(w.weapons.stats.fired, 7);
    assert!(
        (38..=40).contains(&bullet_alive_ticks),
        "pistol bullet lived {bullet_alive_ticks} sim ticks (expected 38..=40 = visible across 20 @ 23.333 Hz steps)"
    );
    let weapon_moves: Vec<i64> = positions
        .windows(2)
        .filter_map(|p| (p[1].1 != p[0].1).then_some((p[1].1 - p[0].1) >> 15))
        .collect();
    // Step 0 spawns & flies (life 20->19); steps 1..18 record 18 more moves; step 19 expires it.
    assert_eq!(weapon_moves.len(), 18);
    assert!(weapon_moves.iter().all(|&d| d == 15), "{weapon_moves:?}");

    // Machine gun: 70 rounds in 140 ticks (23.333/s, 5 rounds per ammo unit),
    // never spawning two bullets on the same tick.
    let mut w = open();
    w.give_weapon(weapon::MACHINE_GUN as i32, 20);
    let mut prev_fired = 0;
    for _ in 0..140 {
        w.step(press(Buttons::FIRE));
        let delta = w.weapons.stats.fired - prev_fired;
        assert!(delta <= 1, "at most 1 MG bullet spawned per tick ({delta})");
        prev_fired = w.weapons.stats.fired;
    }
    assert_eq!(w.weapons.stats.fired, 70);
    assert_eq!(w.arms.ammo[weapon::MACHINE_GUN], 6);

    // Rocket launcher: 4 rockets in 140 ticks (weapon steps 0, 20, 40, 60 = ~1.17/s).
    let mut w = open();
    w.give_weapon(weapon::ROCKET as i32, 20);
    run(&mut w, Buttons::FIRE, 140);
    assert_eq!(w.weapons.stats.fired, 4);
    assert_eq!(w.arms.ammo[weapon::ROCKET], 16);

    // Flamethrower: single puff is visible for 9 weapon steps (~19 sim ticks / 380 ms)
    // and expires on the 10th step, matching `fl_single` (9 game frames / 385 ms).
    let mut w = open();
    w.give_weapon(weapon::FLAME as i32, 20);
    let mut flame_ticks = 0u32;
    for _ in 0..60 {
        let btn = if w.weapons.stats.fired == 0 {
            Buttons::FIRE
        } else {
            Buttons::NONE
        };
        w.step(press(btn));
        if w.weapons.alive() > 0 {
            flame_ticks += 1;
        } else if flame_ticks > 0 {
            break;
        }
    }
    assert_eq!(w.weapons.stats.fired, 1);
    assert!(
        (18..=22).contains(&flame_ticks),
        "flame puff lived {flame_ticks} sim ticks (expected ~19 = 9 visible steps @ 23.333 Hz)"
    );

    // Shots fly on over water on their own layer, to the wall beyond it.
    let over_water = || {
        let mut b = CmpBuilder::new(1);
        street(&mut b, 5..20, 5..20);
        for x in 5..20 {
            for y in 12..14 {
                b.set(x, y, 2, block(0x10));
            }
        }
        b.set(10, 14, 2, block(BUILDING));
        let mut w = world(&b, south(10, 10));
        w.peds.clear();
        w.traffic.clear();
        w
    };
    for (gun, hit) in [
        (weapon::ROCKET, "rocket burst on a wall at block (10,14,"),
        (weapon::PISTOL, "hit a wall at"),
    ] {
        let mut w = over_water();
        w.give_weapon(gun as i32, 5);
        let mut seen = Vec::new();
        for t in 0..60 {
            w.step(press(if t == 0 { Buttons::FIRE } else { Buttons::NONE }));
            seen.extend(w.drain_log().into_iter().map(|l| l.text));
        }
        assert!(
            seen.iter()
                .any(|l| l.contains(hit) && l.contains("(10,14,")),
            "weapon {gun}: {seen:?}"
        );
        assert!(!seen.iter().any(|l| l.contains("water")), "{seen:?}");
    }

    // A rocket into a wall leaves one fire on this side of it, 10 px back
    // along its line, which burns for 1100 ticks (GTA8.EXE, the owner's
    // play; AmiGTA1 lights three for 250).
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..20, 5..20);
    b.set(10, 14, 2, block(BUILDING));
    let mut w = world(&b, south(10, 10));
    w.peds.clear();
    w.traffic.clear();
    w.give_weapon(weapon::ROCKET as i32, 1);
    let burning = |w: &ppc_sim::world::World| {
        w.weapons
            .fires
            .iter()
            .filter(|f| f.ticks > 0)
            .copied()
            .collect::<Vec<_>>()
    };
    let mut lit = None;
    for t in 0..1300u32 {
        w.step(press(if t == 0 { Buttons::FIRE } else { Buttons::NONE }));
        let fires = burning(&w);
        match lit {
            None if !fires.is_empty() => {
                assert_eq!(fires.len(), 1, "one fire, not AmiGTA1's three");
                let f = fires[0];
                assert_eq!(f.ticks, 1100);
                assert_eq!(f.layer, 2);
                assert!(
                    ((f.x >> 16) - (10 * 32 + 16)).abs() <= 1,
                    "on the rocket's line: x {}",
                    f.x >> 16
                );
                let back = 14 * 32 - (f.y >> 16);
                // 10 px back from where the rocket was before the wall,
                // up to one 7.5 px step short of it.
                assert!((10..=18).contains(&back), "{back} px short of the wall");
                lit = Some(t);
            }
            Some(at) if fires.is_empty() => {
                assert_eq!(t - at, 1100, "burnt for {} ticks", t - at);
                lit = None;
                break;
            }
            _ => {}
        }
    }
    assert!(lit.is_none(), "the fire never lit or never went out");

    // A rocket's blast that sets a man alight without killing him pays when
    // he has burnt to death, as burnt (GTA8.EXE, the owner's play): 1000 for
    // a passer-by, nothing before.
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..20, 5..20);
    b.set(10, 14, 2, block(BUILDING));
    let mut w = world(&b, south(10, 10));
    w.peds.clear();
    w.traffic.clear();
    // Lying 24 px to the side of the wall's face: past the blast's 17 px,
    // inside its 30.
    let at = ((336 + 24) << 16, 440 << 16);
    assert!(w.peds.drop_ped(at.0, at.1, 2, 0, -1, 0));
    let i = w
        .peds
        .p
        .iter()
        .position(|p| p.alive && (p.x, p.y) == at)
        .unwrap();
    w.peds.p[i].down = 10_000;
    w.give_weapon(weapon::ROCKET as i32, 5);
    let mut alight = None;
    let mut paid = None;
    for t in 0..300 {
        w.step(press(if t == 0 { Buttons::FIRE } else { Buttons::NONE }));
        let log = w.drain_log();
        if alight.is_none() && w.peds.p[i].burn > 0 {
            alight = Some(t);
            assert_eq!(w.score.score, 0, "paid as he caught fire");
        }
        if log
            .iter()
            .any(|l| l.text.contains("burnt to death, 1000 points"))
        {
            paid = Some(t);
            break;
        }
    }
    let (alight, paid) = (
        alight.expect("never caught fire"),
        paid.expect("never paid"),
    );
    assert!(w.peds.p[i].corpse);
    assert_eq!(paid - alight, ppc_sim::peds::BURN_TICKS as u32);
    assert_eq!(w.score.score, 1000);

    // Bullet splat against a building wall lasts 5 weapon steps (~10-11 sim ticks / ~214 ms).
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..20, 5..20);
    b.set(10, 12, 2, block(BUILDING));
    let mut w = world(&b, south(10, 10));
    w.peds.clear();
    w.traffic.clear();
    w.give_weapon(weapon::PISTOL as i32, 5);
    let mut splat_ticks = 0u32;
    let mut saw_initial_five = false;
    for _ in 0..60 {
        let btn = if w.weapons.stats.fired == 0 {
            Buttons::FIRE
        } else {
            Buttons::NONE
        };
        w.step(press(btn));
        let ticks = w.weapons.splats[0].ticks;
        if ticks > 0 {
            if splat_ticks == 0 {
                saw_initial_five = ticks == 5;
            }
            splat_ticks += 1;
        } else if splat_ticks > 0 {
            break;
        }
    }
    assert!(saw_initial_five, "initial splat lifetime should be 5 steps");
    assert!(
        (9..=13).contains(&splat_ticks),
        "splat visible for {splat_ticks} sim ticks (expected ~10-11 = 5 @ 23.333 Hz)"
    );
}

#[test]
fn a_right_hand_drive_car_is_got_into_and_out_of_on_its_right() {
    use ppc_sim::cars::{door_point, door_side};

    // London's G24 door records have a negative `rpx`: the door, its art and
    // the get-in frames are all on the right.
    let mut rhd = saloon();
    rhd.doors[0].rpx = -24;
    assert_eq!(door_side(&saloon()), -1);
    assert_eq!(door_side(&rhd), 1);
    // Facing south, the right flank is west.
    let (dx, dy) = door_point(&rhd, 0, 0, 128);
    assert_eq!((dx >> 16, dy >> 16), (-12, -3));

    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.cars[0] = rhd;
    // Parked south 20 px east of him: its door (west) faces him.
    w.park(0, 20, 0, 128);
    let car_x = standing(&w, 0).x;
    w.step(press(Buttons::ENTER));
    assert!(matches!(w.doing, Doing::Entering(e) if e.over.is_none()));
    let mut saw_pull_angle = false;
    for _ in 0..100 {
        w.step(press(Buttons::NONE));
        if w.doing == Doing::Driving {
            break;
        }
        if let Doing::Entering(e) = w.doing
            && e.walk_t >= e.walk_len
        {
            assert!(i64::from(w.player.x) < car_x, "at the west (right) door");
            if w.player_frame() == Some(27) {
                saw_pull_angle |= w.player.angle == 160;
            }
        }
    }
    assert_eq!(w.doing, Doing::Driving);
    assert!(saw_pull_angle, "angle turns face + 32 at door pull (27)");

    w.step(press(Buttons::ENTER));
    assert!(matches!(w.doing, Doing::Exiting(_)));
    run(&mut w, Buttons::NONE, 60);
    assert_eq!(w.doing, Doing::OnFoot);
    let car = standing(&w, 0);
    assert!(
        i64::from(w.player.x) < car.x - (8 << 16),
        "out on the west (right) flank"
    );
    assert_eq!(w.player.angle, 160, "stands turned face + 32");
}

#[test]
fn door_geometry_and_enter_exit_sequences() {
    use ppc_sim::cars::{ENTER_SEQ, PED_CAR_MARGIN, door_point};
    use ppc_sim::vehicle::CLASS_BIKE;

    let sal = saloon();
    let coach = bus();
    // Coach SOUTH (128): front cab door is +25 world px south (`d.rpy / 2`),
    // +13 east (`d.rpx / 2`).
    let (dx, dy) = door_point(&coach, 0, 0, 128);
    assert_eq!((dx >> 16, dy >> 16), (13, 25));
    let (sx, sy) = door_point(&sal, 0, 0, 128);
    assert_eq!((sx >> 16, sy >> 16), (12, -3));

    // Car enter & exit on Coach: cab station, ENTER_SEQ with 27, face - 32 turn,
    // player drawn under car, exit 16..=23 clear of body.
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.peds.clear();
    w.park(1, -20, -25, 128);
    let coach_y = standing(&w, 0).y;
    let cab_y = coach_y + (25 << 16);
    w.step(press(Buttons::ENTER));
    let mut frames = Vec::new();
    let mut saw_under = false;
    let mut saw_pull_angle = false;
    for _ in 0..100 {
        w.step(press(Buttons::NONE));
        if w.doing == Doing::Driving {
            break;
        }
        if let Doing::Entering(e) = w.doing
            && e.walk_t >= e.walk_len
        {
            saw_under |= w.player_under_car();
            let f = w.player_frame().unwrap();
            if frames.last() != Some(&f) {
                frames.push(f);
            }
            // Must stay by the front cab doorway rather than sliding back to cy.
            assert!(
                (i64::from(w.player.y) - cab_y).abs() <= (3 << 16),
                "player dragged along Coach body: y={}, cab={cab_y}",
                w.player.y >> 16
            );
            if f == 27 {
                saw_pull_angle |= w.player.angle == 96;
            }
        } else {
            assert!(!w.player_under_car());
        }
    }
    assert_eq!(w.doing, Doing::Driving);
    assert!(saw_under, "car must draw over entering player");
    assert!(saw_pull_angle, "angle turns face - 32 at door pull (27)");
    assert_eq!(frames, vec![26, 27, 25, 29, 30, 31, 32, 33]);
    assert!(ENTER_SEQ.contains(&27));

    w.step(press(Buttons::ENTER));
    let mut exit_frames = Vec::new();
    let mut exit_under = false;
    for _ in 0..50 {
        w.step(press(Buttons::NONE));
        if w.doing == Doing::OnFoot {
            break;
        }
        exit_under |= w.player_under_car();
        let f = w.player_frame().unwrap();
        if exit_frames.last() != Some(&f) {
            exit_frames.push(f);
        }
    }
    assert_eq!(w.doing, Doing::OnFoot);
    assert!(exit_under);
    assert_eq!(exit_frames, vec![16, 17, 18, 19, 20, 21, 22, 23]);
    assert_eq!(w.player.angle, 96);
    assert!(
        w.traffic
            .car_at(
                &w.cars,
                w.player.x.into(),
                w.player.y.into(),
                w.player.layer,
                PED_CAR_MARGIN,
            )
            .is_none(),
        "exited clear of car margin"
    );

    // Bike mount (81..=83) and dismount (86..=88 facing face - 64 immediately),
    // never drawn under the bike.
    let bike = CarInfo {
        width: 16,
        length: 38,
        vert: 14,
        vtype: CLASS_BIKE,
        model: 2,
        doors: vec![CarDoor {
            rpy: 2,
            rpx: 8,
            object: 0,
            delta: 0,
        }],
        ..saloon()
    };
    let cmp = Cmp::parse(&b.build()).unwrap();
    let mut bw = World::new(
        SimMap::new(cmp, WallTiles::gta(1)),
        vec![sal, coach, bike],
        SimView::GAME,
        south(15, 15),
    );
    bw.drain_log();
    bw.peds.clear();
    bw.park(2, 0, 12, 64);
    bw.step(press(Buttons::ENTER));
    let mut b_in = Vec::new();
    for _ in 0..50 {
        bw.step(press(Buttons::NONE));
        if bw.doing == Doing::Driving {
            break;
        }
        assert!(!bw.player_under_car());
        if let Doing::Entering(e) = bw.doing
            && e.walk_t >= e.walk_len
        {
            let f = bw.player_frame().unwrap();
            if b_in.last() != Some(&f) {
                b_in.push(f);
            }
        }
    }
    assert_eq!(b_in, vec![81, 82, 83]);
    assert_eq!(bw.player_frame(), Some(84));

    bw.step(press(Buttons::ENTER));
    let mut b_out = Vec::new();
    for _ in 0..30 {
        bw.step(press(Buttons::NONE));
        if bw.doing == Doing::OnFoot {
            break;
        }
        assert!(!bw.player_under_car());
        assert_eq!(bw.player.angle, 0, "bike dismount faces face - 64");
        let f = bw.player_frame().unwrap();
        if b_out.last() != Some(&f) {
            b_out.push(f);
        }
    }
    assert_eq!(bw.doing, Doing::OnFoot);
    assert_eq!(b_out, vec![86, 87, 88]);
    assert_eq!(bw.player.angle, 0);
}

#[test]
fn far_side_enter_on_bus_walks_around_body() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.peds.clear();
    // Coach facing SOUTH 20 px east: player is on the non-door (west) flank.
    w.park(1, 20, 0, 128);
    w.step(press(Buttons::ENTER));
    assert!(matches!(w.doing, Doing::Entering(e) if e.over.is_none() && e.via_n == 2));
    for _ in 0..160 {
        w.step(press(Buttons::NONE));
        if w.doing == Doing::Driving {
            break;
        }
        if let Doing::Entering(e) = w.doing
            && (e.walk_t < e.walk_len || e.via_n > 0)
        {
            let ci = &w.cars[e.car.model];
            let (hl, hw) = ppc_sim::cars::half_size(ci);
            assert!(
                !ppc_sim::cars::body_hit(
                    e.car.x.into(),
                    e.car.y.into(),
                    e.car.face,
                    hl,
                    hw,
                    w.player.x.into(),
                    w.player.y.into(),
                    0,
                ),
                "player clipped through Coach body while walking round"
            );
        }
    }
    assert_eq!(w.doing, Doing::Driving);
}

#[test]
fn jump_at_bus_from_outside_slides_under() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.peds.clear();
    w.player.angle = 64;
    // Coach facing SOUTH, west flank 26 px east of him (center +26, hw=10 -> flank at +16).
    w.park(1, 26, 0, 128);
    let bus = standing(&w, 0);
    run(&mut w, Buttons::UP, 20);
    assert!(
        i64::from(w.player.x) < bus.x - (10 << 16),
        "held outside west flank"
    );
    w.step(press(Buttons::UP.with(Buttons::HANDBRAKE, true)));
    assert!(matches!(w.doing, Doing::Sliding(_)));
    assert_eq!(w.player_frame(), Some(41));
    assert!(w.player_under_car());
    run(&mut w, Buttons::NONE, 80);
    assert_eq!(w.doing, Doing::OnFoot);
    assert!(log_has(&mut w, "player: out from under"));
    assert!(
        i64::from(w.player.x) > bus.x + (10 << 16),
        "slid all the way out onto the east flank"
    );
}

#[test]
fn flush_wall_enter_refused_and_vault_turns_off_roof() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    for y in 5..25 {
        b.set(16, y, 2, block(BUILDING));
    }
    let mut w = world(&b, south(15, 15));
    w.peds.clear();
    // Flush east against block 16 (wall at x = 512 px); saloon hw = 7 -> center at +9 px = 505 px.
    w.park(0, 9, 0, 128);
    let car_y = standing(&w, 0).y;
    w.step(press(Buttons::ENTER));
    assert_eq!(w.doing, Doing::OnFoot);
    assert!(log_has(
        &mut w,
        "door blocked by a building - cannot get in"
    ));
    assert_eq!(w.traffic.standing().count(), 1);

    // Run east from the clear west side and press SPACE: vault turns off north onto clear road.
    w.player.x = 488 << 16;
    w.player.angle = 64;
    run(&mut w, Buttons::UP, 10);
    w.step(press(Buttons::UP.with(Buttons::HANDBRAKE, true)));
    assert!(matches!(w.doing, Doing::Vaulting(_)));
    run(&mut w, Buttons::NONE, 80);
    assert_eq!(w.doing, Doing::OnFoot);
    let (bx, by) = w.player.block();
    assert!(bx < 16, "never dropped into east building column {bx}");
    assert_ne!(
        w.map.nav_ground(bx, by, w.player.layer),
        BUILDING as u8 >> 4
    );
    assert!(
        i64::from(w.player.y) < car_y - (10 << 16),
        "turned north along roof off the wall edge"
    );
}

#[test]
fn blocked_door_exit_forward_on_north_car_bus_and_l_corner() {
    // 1. NORTH saloon (face = 0): door on west flank blocked -> vaults straight NORTH (heading 0).
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.peds.clear();
    w.put_in_car(0, 15, 15, 0);
    w.park(0, -16, 0, 0);
    let y0 = i64::from(w.player.y);
    w.step(press(Buttons::ENTER));
    assert!(log_has(
        &mut w,
        "car: door blocked by a car - over the roof, heading 0"
    ));
    run(&mut w, Buttons::NONE, 80);
    assert_eq!(w.doing, Doing::OnFoot);
    assert!(i64::from(w.player.y) < y0 - (15 << 16));

    // 2. SOUTH Coach (model 1, length = 120, cab door at dy = +25): door
    //    blocked -> clears full roof along heading 128.
    let mut bw = world(&b, south(15, 15));
    bw.peds.clear();
    bw.put_in_car(1, 15, 15, 128);
    bw.park(0, 17, 25, 128);
    let by0 = i64::from(bw.player.y);
    bw.step(press(Buttons::ENTER));
    assert!(log_has(
        &mut bw,
        "car: door blocked by a car - over the roof, heading 128"
    ));
    run(&mut bw, Buttons::NONE, 100);
    assert_eq!(bw.doing, Doing::OnFoot);
    assert!(
        i64::from(bw.player.y) > by0 + (28 << 16),
        "cleared front bumper of 120-px Coach instead of stopping mid-roof"
    );

    // 3. SOUTH saloon pinned flush in an L-corner (walls at x = 16 and y = 16).
    let mut lb = CmpBuilder::new(1);
    street(&mut lb, 5..25, 5..25);
    for y in 5..25 {
        lb.set(16, y, 2, block(BUILDING));
    }
    for x in 5..25 {
        lb.set(x, 16, 2, block(BUILDING));
    }
    let mut lw = world(&lb, south(15, 15));
    lw.peds.clear();
    lw.put_in_car(0, 15, 15, 128);
    {
        let v = &mut lw.driven.as_mut().unwrap().veh;
        v.x = 505 << 16;
        v.ox = 505 << 16;
        v.y = 497 << 16;
        v.oy = 497 << 16;
    }
    lw.step(press(Buttons::ENTER));
    assert!(matches!(lw.doing, Doing::Vaulting(_)));
    run(&mut lw, Buttons::NONE, 100);
    assert_eq!(lw.doing, Doing::OnFoot);
    let (bx, by) = lw.player.block();
    assert!(bx < 16 && by < 16, "exited onto clear road at ({bx},{by})");
    assert_ne!(
        lw.map.nav_ground(bx, by, lw.player.layer),
        BUILDING as u8 >> 4
    );
}

#[test]
fn shooting_a_ped_leaves_a_blood_splat_and_pool() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.peds.clear();
    // Place a ped directly south of the player (facing north).
    w.drop_ped(0, 24, 0);
    w.arms.give(ppc_sim::weapons::weapon::PISTOL, 10);

    // Fire until the bullet hits the ped.
    for _ in 0..20 {
        w.step(press(Buttons::FIRE));
        if w.peds.stats.shot > 0 {
            break;
        }
    }
    assert_eq!(w.peds.stats.shot, 1, "bullet should hit the ped");
    assert_eq!(
        w.marks.stat_splats, 1,
        "shooting a ped should immediately leave a blood splat"
    );
    assert!(
        w.marks
            .ground_sprites()
            .iter()
            .any(|m| m.object == ppc_sim::marks::OBJ_SPLAT),
        "OBJ_SPLAT should be in ground_sprites right after the shot"
    );

    // Let the ped finish falling into a corpse so the blood pool also appears.
    run(&mut w, Buttons::NONE, 30);
    assert!(
        w.marks.stat_pools >= 1,
        "shot corpse should also bleed a blood pool"
    );
    assert!(
        w.marks
            .ground_sprites()
            .iter()
            .any(|m| m.object == ppc_sim::marks::OBJ_POOL),
        "OBJ_POOL should be in ground_sprites after the ped dies"
    );
}

#[test]
fn running_over_a_ped_leaves_a_blood_splat_and_bloody_tyre_marks() {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 10));
    w.peds.clear();
    w.put_in_car(0, 15, 10, 128);

    // Accelerate straight south (not sliding) so the car is at run-over speed.
    run(&mut w, Buttons::UP, 25);
    assert_eq!(w.marks.stat_bloody, 0);
    assert_eq!(w.marks.stat_splats, 0);

    // Drop a ped right ahead of the moving car and drive straight through.
    w.drop_ped(0, 24, 64);
    run(&mut w, Buttons::UP, 30);

    assert_eq!(w.peds.stats.runover, 1, "car should run over the ped");
    assert_eq!(
        w.marks.stat_splats, 1,
        "running over a ped should leave a blood splat"
    );
    assert!(
        w.marks.stat_bloody >= 4,
        "wheels should leave multiple red bloody tyre marks after running over a ped (got {})",
        w.marks.stat_bloody
    );
    let sprites = w.marks.ground_sprites();
    assert!(
        sprites
            .iter()
            .any(|m| m.object == ppc_sim::marks::OBJ_SPLAT),
        "OBJ_SPLAT should be drawn on the ground"
    );
    assert!(
        sprites
            .iter()
            .any(|m| m.object == ppc_sim::marks::OBJ_BLOODY),
        "OBJ_BLOODY tyre marks should be drawn on the ground"
    );
}

#[test]
fn vehicles_knock_over_cones() {
    use ppc_formats::cmp::StartupObject;
    use ppc_sim::cones::OBJ_CONE;

    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    // Place a cone directly south of the player's starting car at (15, 13).
    let cone_x = ((15 * 32 + 16) * 2) as i16;
    let cone_y = ((13 * 32 + 16) * 2) as i16;
    b.object(StartupObject {
        x: cone_x,
        y: cone_y,
        z: 255,
        kind: OBJ_CONE,
        remap: 0,
        rotation: 0,
        pitch: 0,
        roll: 0,
    });
    // Place a second cone at (18, 12) for a traffic car to hit.
    let tcone_x = ((18 * 32 + 16) * 2) as i16;
    let tcone_y = ((12 * 32 + 16) * 2) as i16;
    b.object(StartupObject {
        x: tcone_x,
        y: tcone_y,
        z: 255,
        kind: OBJ_CONE,
        remap: 0,
        rotation: 0,
        pitch: 0,
        roll: 0,
    });

    let mut w = world(&b, south(15, 10));
    assert_eq!(w.cones.c.len(), 2);
    assert!(!w.cones.c[0].knocked);
    assert!(!w.cones.c[1].knocked);

    // Put the player in a car at (15, 10) facing south, and drive through cone 0.
    w.put_in_car(0, 15, 10, 128);
    run(&mut w, Buttons::UP, 45);
    assert!(
        w.cones.c[0].knocked,
        "player vehicle should knock over cone 0"
    );
    assert!(!w.cones.c[1].knocked, "cone 1 should still be upright");

    // Let cone 0 settle and check checkpoint round-trip.
    run(&mut w, Buttons::NONE, 40);
    assert_eq!(w.cones.c[0].frame(), 1);
    let saved = w.checkpoint().expect("checkpoint");
    let hash_before = w.hash();
    w.restore_checkpoint(&saved).expect("restore");
    assert_eq!(w.hash(), hash_before);
    assert!(w.cones.c[0].knocked);

    // A stationary parked traffic car right next to cone 1 must not knock it over.
    w.traffic.clear();
    w.park(0, 0, 0, 128);
    w.traffic.cars[0].x = i64::from(tcone_x) << 15;
    w.traffic.cars[0].y = i64::from(tcone_y) << 15;
    run(&mut w, Buttons::NONE, 10);
    assert!(
        !w.cones.c[1].knocked,
        "stationary car must not knock cone 1"
    );

    // Knock that traffic car so it slides south through cone 1.
    let tc = &mut w.traffic.cars[0];
    tc.y = (i64::from(tcone_y) << 15) - (32 << 16);
    tc.knock = 20;
    tc.kvy = 3 << 16;
    run(&mut w, Buttons::NONE, 20);
    assert!(
        w.cones.c[1].knocked,
        "moving traffic vehicle should knock over cone 1"
    );
    assert_eq!(w.cones.stat_knocked, 2);
}

/// A roadblock's barrier holds ordinary traffic; he breaks through it at the
/// cost of half his speed, and a restored checkpoint plays on the same.
#[test]
fn a_roadblock_barrier_stops_traffic_and_slows_the_player() {
    let mut w = city_world(FAR_STATION, south(28, 28));
    w.peds.clear();
    w.score.force_level(3);
    w.step(TickInput::default());
    let bars = w.barricades.standing();
    assert!(bars > 0);
    let saved = w.checkpoint().unwrap();
    run(&mut w, Buttons::NONE, 250);
    assert_eq!(w.barricades.standing(), bars, "traffic waits at them");
    let hash = w.hash();
    w.restore_checkpoint(&saved).unwrap();
    run(&mut w, Buttons::NONE, 250);
    assert_eq!(w.hash(), hash);

    let b = *w.barricades.b.iter().find(|b| b.angle == 64).unwrap();
    let (bx, by) = ((b.x >> 21) as i32, (b.y >> 21) as i32);
    w.traffic.clear();
    w.peds.clear();
    w.put_in_car(0, bx - 5, by, 64);
    let mut fell = None;
    for _ in 0..400 {
        let before = w.driven.as_ref().unwrap().veh.vx;
        w.step(TickInput::new(Buttons::UP));
        if w.barricades.b.iter().any(|b| b.crashed) {
            fell = Some((before, w.driven.as_ref().unwrap().veh.vx));
            break;
        }
    }
    let (before, after) = fell.expect("he breaks through");
    assert!(after > 0 && after < before * 3 / 4, "{before} -> {after}");
}

#[test]
fn vehicles_crash_through_barricades() {
    use ppc_formats::cmp::StartupObject;
    use ppc_sim::barricades::OBJ_BARRICADE;

    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let bar_x = ((15 * 32 + 16) * 2) as i16;
    let bar_y = ((13 * 32 + 16) * 2) as i16;
    b.object(StartupObject {
        x: bar_x,
        y: bar_y,
        z: 255,
        kind: OBJ_BARRICADE,
        remap: 0,
        rotation: 0,
        pitch: 0,
        roll: 0,
    });
    let tbar_x = ((18 * 32 + 16) * 2) as i16;
    let tbar_y = ((12 * 32 + 16) * 2) as i16;
    b.object(StartupObject {
        x: tbar_x,
        y: tbar_y,
        z: 255,
        kind: OBJ_BARRICADE,
        remap: 0,
        rotation: 0,
        pitch: 0,
        roll: 0,
    });

    let mut w = world(&b, south(15, 10));
    assert_eq!(w.barricades.b.len(), 2);
    assert!(!w.barricades.b[0].crashed);
    assert!(!w.barricades.b[1].crashed);

    // Player drives south through barricade 0.
    w.put_in_car(0, 15, 10, 128);
    run(&mut w, Buttons::UP, 45);
    assert!(
        w.barricades.b[0].crashed,
        "player vehicle should crash barricade 0"
    );
    assert!(
        !w.barricades.b[1].crashed,
        "barricade 1 should still be upright"
    );

    run(&mut w, Buttons::NONE, 40);
    assert_eq!(w.barricades.b[0].frame(), 9);
    let saved = w.checkpoint().expect("checkpoint");
    let hash_before = w.hash();
    w.restore_checkpoint(&saved).expect("restore");
    assert_eq!(w.hash(), hash_before);
    assert!(w.barricades.b[0].crashed);

    // Stationary parked car right on barricade 1 must not crash it.
    w.traffic.clear();
    w.park(0, 0, 0, 128);
    w.traffic.cars[0].x = i64::from(tbar_x) << 15;
    w.traffic.cars[0].y = i64::from(tbar_y) << 15;
    run(&mut w, Buttons::NONE, 10);
    assert!(
        !w.barricades.b[1].crashed,
        "stationary car must not crash barricade 1"
    );

    // Knock that traffic car so it slides south through barricade 1.
    let tc = &mut w.traffic.cars[0];
    tc.y = (i64::from(tbar_y) << 15) - (32 << 16);
    tc.knock = 20;
    tc.kvy = 3 << 16;
    run(&mut w, Buttons::NONE, 20);
    assert!(
        w.barricades.b[1].crashed,
        "moving traffic vehicle should crash barricade 1"
    );
    assert_eq!(w.barricades.stat_crashed, 2);
}

#[test]
fn vehicles_knock_over_barrels() {
    use ppc_formats::cmp::StartupObject;
    use ppc_sim::barrels::OBJ_BARREL;

    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let barrel_x = ((15 * 32 + 16) * 2) as i16;
    let barrel_y = ((13 * 32 + 16) * 2) as i16;
    b.object(StartupObject {
        x: barrel_x,
        y: barrel_y,
        z: 255,
        kind: OBJ_BARREL,
        remap: 0,
        rotation: 0,
        pitch: 0,
        roll: 0,
    });
    let tbarrel_x = ((18 * 32 + 16) * 2) as i16;
    let tbarrel_y = ((12 * 32 + 16) * 2) as i16;
    b.object(StartupObject {
        x: tbarrel_x,
        y: tbarrel_y,
        z: 255,
        kind: OBJ_BARREL,
        remap: 0,
        rotation: 0,
        pitch: 0,
        roll: 0,
    });

    let mut w = world(&b, south(15, 10));
    assert_eq!(w.barrels.b.len(), 2);
    assert!(!w.barrels.b[0].knocked);
    assert!(!w.barrels.b[1].knocked);

    // Player drives south through barrel 0.
    w.put_in_car(0, 15, 10, 128);
    run(&mut w, Buttons::UP, 45);
    assert!(
        w.barrels.b[0].knocked,
        "player vehicle should knock over barrel 0"
    );
    assert!(!w.barrels.b[1].knocked, "barrel 1 should still be upright");

    run(&mut w, Buttons::NONE, 40);
    assert_eq!(w.barrels.b[0].frame(), 2);
    let saved = w.checkpoint().expect("checkpoint");
    let hash_before = w.hash();
    w.restore_checkpoint(&saved).expect("restore");
    assert_eq!(w.hash(), hash_before);
    assert!(w.barrels.b[0].knocked);

    // Stationary parked car right on barrel 1 must not knock it over.
    w.traffic.clear();
    w.park(0, 0, 0, 128);
    w.traffic.cars[0].x = i64::from(tbarrel_x) << 15;
    w.traffic.cars[0].y = i64::from(tbarrel_y) << 15;
    run(&mut w, Buttons::NONE, 10);
    assert!(
        !w.barrels.b[1].knocked,
        "stationary car must not knock barrel 1"
    );

    // Knock that traffic car so it slides south through barrel 1.
    let tc = &mut w.traffic.cars[0];
    tc.y = (i64::from(tbarrel_y) << 15) - (32 << 16);
    tc.knock = 20;
    tc.kvy = 3 << 16;
    run(&mut w, Buttons::NONE, 20);
    assert!(
        w.barrels.b[1].knocked,
        "moving traffic vehicle should knock over barrel 1"
    );
    assert_eq!(w.barrels.stat_knocked, 2);
}

#[test]
fn vehicles_smash_crate_stacks() {
    use ppc_formats::cmp::StartupObject;
    use ppc_sim::boxes::OBJ_CRATE_STACK;
    use ppc_sim::pickups::CRATE_SMASH_LIFE;

    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let crate_at = |x: i32, y: i32, remap: u8| StartupObject {
        x: ((x * 32 + 16) * 2) as i16,
        y: ((y * 32 + 16) * 2) as i16,
        z: 255,
        kind: OBJ_CRATE_STACK,
        remap,
        rotation: 0,
        pitch: 0,
        roll: 0,
    };
    b.object(crate_at(15, 13, 0));
    b.object(crate_at(18, 12, 0));
    // A parked car whose model is 0x59 is not a crate.
    b.object(crate_at(21, 12, 128));

    let mut w = world(&b, south(15, 10));
    assert_eq!(w.crates.c.len(), 2);
    assert!(w.crates.c.iter().all(|c| c.intact()));

    // Player drives south through crate 0; crate 1 is left alone.
    w.put_in_car(0, 15, 10, 128);
    run(&mut w, Buttons::UP, 45);
    assert!(!w.crates.c[0].intact(), "the car should smash crate 0");
    assert!(w.crates.c[1].intact(), "crate 1 should still be whole");
    assert_eq!(w.crates.stat_smashed, 1);
    assert!(w.crates.c[0].smash_frame().is_some(), "the splinters play");

    let saved = w.checkpoint().expect("checkpoint");
    let hash_before = w.hash();
    w.restore_checkpoint(&saved).expect("restore");
    assert_eq!(w.hash(), hash_before);

    run(&mut w, Buttons::NONE, CRATE_SMASH_LIFE as u32 + 2);
    assert_eq!(
        w.crates.c[0].smash_frame(),
        Some(ppc_sim::pickups::CRATE_SMASH_FRAMES),
        "the debris stays"
    );
    assert_ne!(w.hash(), hash_before, "the smashed crate is in the hash");

    // A stationary parked car on crate 1 leaves it whole; a knocked one smashes it.
    w.traffic.clear();
    w.park(0, 0, 0, 128);
    w.traffic.cars[0].x = w.crates.c[1].x;
    w.traffic.cars[0].y = w.crates.c[1].y;
    run(&mut w, Buttons::NONE, 10);
    assert!(w.crates.c[1].intact(), "a parked car does not smash it");
    let tc = &mut w.traffic.cars[0];
    tc.y = w.crates.c[1].y - (32 << 16);
    tc.knock = 20;
    tc.kvy = 3 << 16;
    run(&mut w, Buttons::NONE, 20);
    assert!(!w.crates.c[1].intact(), "moving traffic smashes crate 1");
    assert_eq!(w.crates.stat_smashed, 2);
}

#[test]
fn vehicles_knock_park_benches_about_and_walkers_pass_through() {
    use ppc_formats::cmp::StartupObject;
    use ppc_sim::benches::OBJ_BENCH;

    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let bench_at = |x: i32, y: i32, rotation: i16, remap: u8| StartupObject {
        x: ((x * 32 + 16) * 2) as i16,
        y: ((y * 32 + 16) * 2) as i16,
        z: 255,
        kind: OBJ_BENCH,
        remap,
        rotation,
        pitch: 0,
        roll: 0,
    };
    b.object(bench_at(15, 13, 0, 0));
    b.object(bench_at(18, 12, 256, 0));
    // A parked car whose model is 8 is not a bench.
    b.object(bench_at(21, 12, 0, 128));

    let mut w = world(&b, south(18, 10));
    assert_eq!(w.benches.b.len(), 2);
    let untouched = w.benches.b[1];

    // The player walks south through bench 1: it neither stops him nor moves.
    run(&mut w, Buttons::UP, 80);
    assert!(
        w.player.block().1 > 12,
        "he walked through: {:?}",
        w.player.block()
    );
    assert_eq!(w.benches.b[1], untouched);

    // Driving south through bench 0 knocks it on and costs the car speed: it
    // is behind a car that met no bench. Bench 1 is left alone.
    let start = w.benches.b[0];
    w.put_in_car(0, 15, 10, 128);
    run(&mut w, Buttons::UP, 60);
    assert!(w.benches.stat_knocked >= 1, "the car should knock bench 0");
    assert_eq!(w.benches.b[1], untouched);
    let mut clear = world(&b, south(18, 10));
    clear.benches.b.clear();
    clear.put_in_car(0, 15, 10, 128);
    run(&mut clear, Buttons::UP, 60);
    let y = |w: &World| w.driven.as_ref().expect("driving").veh.oy;
    assert!(y(&w) > start.y, "the bench does not stop the car");
    assert!(y(&w) < y(&clear), "the bench slows it");

    let saved = w.checkpoint().expect("checkpoint");
    let hash_before = w.hash();
    w.restore_checkpoint(&saved).expect("restore");
    assert_eq!(w.hash(), hash_before);

    run(&mut w, Buttons::NONE, 120);
    let bench = w.benches.b[0];
    assert!(!bench.moving());
    assert_eq!(bench.frame(), 0, "upright again, not broken");
    assert!(bench.y > start.y, "it was knocked south");
    assert_ne!(bench.angle, start.angle, "it was turned");
}

#[test]
fn vehicles_knock_over_trash_cans() {
    use ppc_formats::cmp::StartupObject;
    use ppc_sim::bins::{OBJ_BIN, OBJ_BIN_LID};

    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let bin_x = ((15 * 32 + 16) * 2) as i16;
    let bin_y = ((13 * 32 + 16) * 2) as i16;
    // Place a trash can with its lid sitting on top, as in NYC.CMP.
    for kind in [OBJ_BIN, OBJ_BIN_LID] {
        b.object(StartupObject {
            x: bin_x,
            y: bin_y,
            z: 255,
            kind,
            remap: 0,
            rotation: 0,
            pitch: 0,
            roll: 0,
        });
    }
    let tbin_x = ((18 * 32 + 16) * 2) as i16;
    let tbin_y = ((12 * 32 + 16) * 2) as i16;
    b.object(StartupObject {
        x: tbin_x,
        y: tbin_y,
        z: 255,
        kind: OBJ_BIN,
        remap: 0,
        rotation: 0,
        pitch: 0,
        roll: 0,
    });

    let mut w = world(&b, south(15, 10));
    assert_eq!(w.bins.b.len(), 3);
    assert!(!w.bins.b[0].knocked);
    assert!(!w.bins.b[1].knocked);
    assert!(!w.bins.b[2].knocked);

    // Player drives south through the trash can and lid pair.
    w.put_in_car(0, 15, 10, 128);
    run(&mut w, Buttons::UP, 45);
    assert!(
        w.bins.b[0].knocked,
        "player vehicle should knock over trash can 0"
    );
    assert!(
        w.bins.b[1].knocked,
        "player vehicle should knock off trash can lid 1"
    );
    assert!(!w.bins.b[2].knocked, "trash can 2 should still be upright");

    run(&mut w, Buttons::NONE, 40);
    assert_eq!(w.bins.b[0].frame(), 1);
    assert_eq!(w.bins.b[1].frame(), 3);
    assert_ne!(
        (w.bins.b[0].x, w.bins.b[0].y),
        (w.bins.b[1].x, w.bins.b[1].y),
        "lid should settle away from the trash can body"
    );
    let saved = w.checkpoint().expect("checkpoint");
    let hash_before = w.hash();
    w.restore_checkpoint(&saved).expect("restore");
    assert_eq!(w.hash(), hash_before);
    assert!(w.bins.b[0].knocked);
    assert!(w.bins.b[1].knocked);

    // Stationary parked car right on trash can 2 must not knock it over.
    w.traffic.clear();
    w.park(0, 0, 0, 128);
    w.traffic.cars[0].x = i64::from(tbin_x) << 15;
    w.traffic.cars[0].y = i64::from(tbin_y) << 15;
    run(&mut w, Buttons::NONE, 10);
    assert!(
        !w.bins.b[2].knocked,
        "stationary car must not knock trash can 2"
    );

    // Knock that traffic car so it slides south through trash can 2.
    let tc = &mut w.traffic.cars[0];
    tc.y = (i64::from(tbin_y) << 15) - (32 << 16);
    tc.knock = 20;
    tc.kvy = 3 << 16;
    run(&mut w, Buttons::NONE, 20);
    assert!(
        w.bins.b[2].knocked,
        "moving traffic vehicle should knock over trash can 2"
    );
    assert_eq!(w.bins.stat_knocked, 3);
}

#[test]
fn player_footsteps_emit_walk_and_run_sfx() {
    use ppc_sim::audio::{AudioEvent, snd};
    use ppc_sim::input::TwinStick;

    let mut b = CmpBuilder::new(1);
    street(&mut b, 10..25, 10..25);
    let mut w = world(&b, south(15, 12));
    w.drain_audio();

    // Standing still emits no footsteps.
    run(&mut w, Buttons::NONE, 20);
    assert!(w.drain_audio().is_empty());

    // Walking one full 8-frame cycle (8 * 7 = 56 ticks): FOOTSTEP_WALK on
    // frames 1 (tick 7) and 6 (tick 42).
    let mut walk_ticks = Vec::new();
    for tick in 1..=56 {
        w.step(press(Buttons::UP.with(Buttons::WALK, true)));
        for ev in w.drain_audio() {
            if let AudioEvent::Sfx { id, .. } = ev {
                walk_ticks.push((tick, id));
            }
        }
    }
    assert_eq!(
        walk_ticks,
        vec![(7, snd::FOOTSTEP_WALK), (42, snd::FOOTSTEP_WALK)]
    );

    // Stopping resets the cycle; running one full 8-frame cycle (8 * 4 = 32
    // ticks): FOOTSTEP_RUN on frames 1 (tick 4) and 5 (tick 20).
    w.step(press(Buttons::NONE));
    w.drain_audio();
    let mut run_ticks = Vec::new();
    for tick in 1..=32 {
        w.step(press(Buttons::UP));
        for ev in w.drain_audio() {
            if let AudioEvent::Sfx { id, .. } = ev {
                run_ticks.push((tick, id));
            }
        }
    }
    assert_eq!(
        run_ticks,
        vec![(4, snd::FOOTSTEP_RUN), (20, snd::FOOTSTEP_RUN)]
    );

    // Twin-stick walking (low stick magnitude) also emits FOOTSTEP_WALK.
    w.step(press(Buttons::NONE));
    w.drain_audio();
    let mut ts_walk = Vec::new();
    let slow_south = TickInput {
        buttons: Buttons::NONE,
        twin_stick: Some(TwinStick {
            move_x: 0,
            move_y: 40,
            aim_angle: None,
        }),
    };
    for tick in 1..=56 {
        w.step(slow_south);
        for ev in w.drain_audio() {
            if let AudioEvent::Sfx { id, .. } = ev {
                ts_walk.push((tick, id));
            }
        }
    }
    assert_eq!(
        ts_walk,
        vec![(7, snd::FOOTSTEP_WALK), (42, snd::FOOTSTEP_WALK)]
    );
}

// ---- Police, traffic, services, trains and tracing on a small city ----

/// The style's police car: model 4, as the traffic looks for.
fn cop_car() -> CarInfo {
    CarInfo {
        model: ppc_sim::traffic::COP_MODEL,
        ..saloon()
    }
}

/// A grid of two-lane roads every 8 blocks over 4..=61 (blocks 4 and 5 of
/// each 8, driving on the right: south at x % 8 = 4, north at 5, west at
/// y % 8 = 4, east at 5), layer 2 on a floor, pavement between, junctions
/// open every way. One patrol route (kind 0xff) starts at the west end of
/// the y = 13 lane; the police station sits at `station`; district 0 covers
/// the whole grid and its roadblock route (kind 0) has nodes on the four
/// roads eighteen blocks out from (28, 28): off the screen, inside the fleet's
/// square.
fn grid_city(station: (u8, u8)) -> Cmp {
    use ppc_formats::cmp::{BlockPos, District, Route};
    let mut b = CmpBuilder::new(1);
    let floor = Block {
        faces: [0, 0, 0, 0, 1],
        ..Block::default()
    };
    for x in 4..=61u8 {
        for y in 4..=61u8 {
            let lane = |v: u8| matches!(v % 8, 4 | 5);
            let top = match (lane(x), lane(y)) {
                (true, true) => block(ROAD | 0x0f),
                (true, false) => block(ROAD | if x % 8 == 4 { 0x02 } else { 0x01 }),
                (false, true) => block(ROAD | if y % 8 == 5 { 0x08 } else { 0x04 }),
                _ => block(PAVEMENT),
            };
            b.set(x, y, 1, floor).set(x, y, 2, top);
        }
    }
    let mut cmp = Cmp::parse(&b.build()).unwrap();
    let at = |x, y| BlockPos { x, y, z: 2 };
    cmp.routes.push(Route {
        kind: 0xff,
        nodes: vec![at(6, 13), at(20, 13)],
    });
    cmp.routes.push(Route {
        kind: 0,
        nodes: vec![at(28, 46), at(29, 10), at(46, 28), at(10, 29)],
    });
    cmp.locations[0][0] = at(station.0, station.1);
    cmp.districts.push(District {
        x: 4,
        y: 4,
        w: 58,
        h: 58,
        sample: 0,
        name: "grid".into(),
    });
    cmp
}

fn city_world(station: (u8, u8), start: Start) -> World {
    let mut w = World::new(
        SimMap::new(grid_city(station), WallTiles::gta(1)),
        vec![saloon(), bus(), cop_car()],
        SimView::GAME,
        start,
    );
    w.drain_log();
    w
}

fn cops(w: &World, kind: u8) -> usize {
    w.traffic.cars[..w.traffic.n]
        .iter()
        .filter(|c| !c.done && c.cop == kind)
        .count()
}

/// Too far (more than 40 blocks) from (28, 28) to send reinforcements.
const FAR_STATION: (u8, u8) = (60, 60);

// A pedestrian four blocks south of an eastbound street. The nearer
// parallel road is cut off on both sides of the player.
fn pursuit_streets() -> World {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..60, 24..36);
    for x in 5..60 {
        for y in 24..36 {
            let tile = match y {
                26 => ROAD | 0x08,
                28 if !(27..=37).contains(&x) => ROAD | 0x04,
                _ => PAVEMENT,
            };
            b.set(x, y, 2, block(tile));
        }
    }
    let mut w = world(&b, south(32, 30));
    w.cars.push(cop_car());
    w.traffic.clear();
    w.traffic.fleet_cap = 0;
    w.traffic.set_view_blocks(8);
    w.traffic.set_wanted(4, false);
    w.traffic
        .set_player(true, w.player.x.into(), w.player.y.into(), 0, 2, 0);
    w.traffic.cop_countdown = 1;
    w
}

fn pursuit_across(surface: u16) -> World {
    let mut b = CmpBuilder::new(1);
    street(&mut b, 4..45, 10..21);
    for x in 4..45 {
        for y in 10..21 {
            let kind = if x < 14 { ROAD | 8 } else { surface };
            b.set(x, y, 2, block(kind));
        }
    }
    let mut w = world(&b, south(28, 15));
    w.cars.push(cop_car());
    let t = &mut w.traffic;
    t.clear();
    t.fleet_cap = 0;
    t.set_view_blocks(12);
    t.cop_place(&w.map, &w.cars, 10, 15, 2, 64, 2).unwrap();
    t.set_wanted(1, false);
    t.set_player(true, centre(28), centre(15), 0, 2, 0);
    t.cop_countdown = 2000;
    w
}

#[test]
fn an_existing_patrol_can_cross_a_plaza_or_go_against_the_arrows() {
    for surface in [PAVEMENT, FIELD, ROAD | 4] {
        let mut w = pursuit_across(surface);
        let mut out = None;
        for i in 0..600 {
            w.traffic.step(&w.map, &w.cars, centre(28), centre(15));
            if let Some((x, y, layer, _)) = w.traffic.take_cop_out() {
                assert_eq!(layer, 2);
                assert!((x - centre(28)).abs().max((y - centre(15)).abs()) < 5 << 21);
                out = Some(i);
                break;
            }
        }
        assert!(
            out.is_some(),
            "surface {surface}, car at {:?}",
            w.traffic.cars[0].block()
        );
    }
}

#[test]
fn stalled_patrol_retries_then_yields_its_slot_without_disappearing() {
    let mut w = pursuit_across(FIELD);
    let t = &mut w.traffic;
    let serial = t.cars[0].serial;
    for tick in 0..560 {
        // Simulate a traffic jam that outlasts both retries.
        t.cars[0].speed = 0;
        t.cars[0].top = 0;
        t.cars[0].cruise = 1;
        t.step(&w.map, &w.cars, centre(18), centre(15));
        if tick < 500 {
            assert_eq!(t.stat_cops_released, 0);
        }
    }
    assert_eq!(t.stat_cops_released, 1);
    assert_eq!(t.n_cop_chasing, 0);
    assert!(t.live().any(|c| c.serial == serial && c.cop == 1));
    t.set_wanted(0, false);
    t.step(&w.map, &w.cars, centre(18), centre(15));
    t.set_wanted(1, false);
    t.step(&w.map, &w.cars, centre(18), centre(15));
    assert_eq!(t.n_cop_chasing, 1);
}

#[test]
fn a_brief_jam_does_not_cancel_a_pursuit_or_change_a_restored_route() {
    let mut w = pursuit_across(PAVEMENT);
    for _ in 0..100 {
        w.traffic.cars[0].cruise = 1;
        w.traffic.cars[0].speed = 0;
        w.traffic.step(&w.map, &w.cars, centre(28), centre(15));
    }
    let mut restored = pursuit_across(PAVEMENT);
    restored
        .restore_checkpoint(&w.checkpoint().unwrap())
        .unwrap();
    for _ in 0..450 {
        for city in [&mut w, &mut restored] {
            city.traffic
                .step(&city.map, &city.cars, centre(28), centre(15));
        }
        assert_eq!(w.hash(), restored.hash());
        if w.traffic.cop_out_req.is_some() {
            break;
        }
    }
    assert_eq!(w.traffic.stat_cops_released, 0);
    assert!(w.traffic.cop_out_req.is_some());
}

#[test]
fn a_cop_uses_the_other_door_when_the_kerb_is_fenced() {
    let mut w = pursuit_streets();
    let t = &mut w.traffic;
    let i = t.cop_place(&w.map, &w.cars, 32, 26, 2, 64, 2).unwrap();
    t.cars[i].speed = 0;
    w.map.set_door_wall(32, 26, 2, true, true);
    for _ in 0..40 {
        t.step(&w.map, &w.cars, centre(32), centre(30));
        if let Some((_, y, z, _)) = t.take_cop_out() {
            assert!(y > centre(26));
            assert_eq!(z, 2);
            return;
        }
    }
    panic!("officer did not use the clear side");
}

#[test]
fn an_officer_cancels_the_exit_when_the_player_drives_away() {
    let (map, cars, mut t) = chase_fleet(31, 13, 64);
    t.set_wanted(1, true);
    let mut x = centre(34);
    for _ in 0..60 {
        t.set_player(true, x, centre(13), 0, 2, 16);
        t.step(&map, &cars, x, centre(13));
        if the_cop(&t).cop_wait > 0 {
            break;
        }
    }
    assert!(the_cop(&t).cop_wait > 0);
    for _ in 0..60 {
        x += 4 << 16;
        t.set_player(true, x, centre(13), 4 << 16, 2, 16);
        t.step(&map, &cars, x, centre(13));
        assert!(t.take_cop_out().is_none());
    }
    assert_eq!(the_cop(&t).cop_wait, 0);
}

#[test]
fn foot_dispatch_respects_each_wanted_level_and_stands_down() {
    for level in 1..=4 {
        let mut w = pursuit_streets();
        let t = &mut w.traffic;
        t.set_wanted(level, false);
        for x in [16, 20, 24, 28] {
            t.cop_place(&w.map, &w.cars, x, 26, 2, 64, 1).unwrap();
        }
        t.cop_countdown = 1000;
        t.step(&w.map, &w.cars, centre(32), centre(30));
        assert_eq!(t.n_cop_chasing, level);
        t.set_wanted(0, false);
        t.step(&w.map, &w.cars, centre(32), centre(30));
        assert_eq!(t.n_cop_chasing, 0);
        assert_eq!(t.n_cop_patrol, 4);
    }
}

#[test]
fn a_patrol_reaches_a_stationary_player_and_finishes_on_foot() {
    let mut w = pursuit_streets();
    w.score.force_level(4);
    let (px, py) = w.player.block();
    let mut patrols = Vec::new();
    for x in [12, 17, 22] {
        let slot = w
            .traffic
            .cop_place(&w.map, &w.cars, x, 26, 2, 64, 2)
            .unwrap();
        patrols.push((w.traffic.cars[slot].serial, false));
    }

    let mut dismounted = false;
    for _ in 0..5_600 {
        w.step(TickInput::new(Buttons::NONE));
        assert_eq!(w.score.level, 4);
        assert_eq!(w.player.block(), (px, py));
        for (serial, arrived) in &mut patrols {
            if let Some(c) = w.traffic.live().find(|c| c.serial == *serial) {
                let (x, y) = c.block();
                // The driver starts the exit timer only from a clear approach.
                *arrived |= c.cop_wait > 0
                    && c.layer == w.player.layer
                    && (x - px).abs().max((y - py).abs()) <= ppc_sim::traffic::COP_NEAR_FOOT;
                dismounted |= *arrived && c.abandoned && !c.wrecked;
            }
        }
        if dismounted
            && w.peds.p.iter().any(|p| {
                p.alive
                    && !p.corpse
                    && p.cop
                    && p.layer == w.player.layer
                    && ((p.x >> 21) as i32 - px)
                        .abs()
                        .max(((p.y >> 21) as i32 - py).abs())
                        <= 2
            })
        {
            return;
        }
    }
    panic!(
        "Officer failed to reach the player: patrol arrivals {patrols:?}, dismounted {dismounted}"
    );
}

#[test]
fn a_foot_reinforcement_uses_the_connected_lane_facing_the_approach() {
    let mut w = pursuit_streets();
    w.traffic
        .step(&w.map, &w.cars, w.player.x.into(), w.player.y.into());
    assert_eq!(w.traffic.stat_cops_made, 1);
    let c = w.traffic.live().find(|c| c.cop == 2).unwrap();
    assert_eq!(c.block(), (18, 26));
    assert_eq!(c.angle, 64);
    assert!(!c.path.is_empty());
    assert_eq!(c.dest_y, 26);
    assert!((c.dest_x - 32).abs() <= 4);
}

#[test]
fn a_foot_reinforcement_cannot_drive_through_a_closed_gate() {
    let mut w = pursuit_streets();
    // Close the crossing all the way across the plaza. A lane-only
    // roadblock can now be bypassed over pavement from either side.
    for y in 24..36 {
        for x in [26, 38] {
            w.map.set_door_wall(x, y, 2, false, true);
        }
    }
    w.traffic
        .step(&w.map, &w.cars, w.player.x.into(), w.player.y.into());
    assert_eq!(w.traffic.stat_cops_made, 0);
}

#[test]
fn a_wall_between_the_street_and_player_blocks_the_foot_approach() {
    let mut w = pursuit_streets();
    for x in 5..60 {
        w.map.set_door_wall(x, 29, 2, true, true);
    }
    w.traffic
        .step(&w.map, &w.cars, w.player.x.into(), w.player.y.into());
    assert_eq!(w.traffic.stat_cops_made, 0);
    for x in 5..60 {
        w.map.set_door_wall(x, 29, 2, true, false);
    }
    w.traffic.cop_countdown = 1;
    w.traffic
        .step(&w.map, &w.cars, w.player.x.into(), w.player.y.into());
    assert_eq!(w.traffic.stat_cops_made, 1);
}

#[test]
fn patrol_cars_give_chase_at_a_wanted_level_and_go_back_on_patrol_when_it_drops() {
    let mut w = city_world(FAR_STATION, south(28, 28));
    let patrol = cops(&w, 1);
    assert!(patrol >= 1, "the 0xff route put a patrol car out");
    assert_eq!(cops(&w, 2), 0);

    w.score.force_level(2);
    w.step(TickInput::default());
    assert_eq!(w.traffic.wanted, 2);
    assert_eq!(cops(&w, 2), patrol, "every patrol car is sent");
    assert_eq!(w.traffic.stat_cops_sent, patrol as u64);

    // They close in over the grid's roads.
    let dist = |w: &World| {
        let (px, py) = w.player.block();
        w.traffic.cars[..w.traffic.n]
            .iter()
            .filter(|c| !c.done && c.cop == 2)
            .map(|c| (c.block().0 - px).abs() + (c.block().1 - py).abs())
            .min()
            .unwrap()
    };
    let start = dist(&w);
    let mut closest = start;
    for _ in 0..28 {
        run(&mut w, Buttons::NONE, 25);
        if cops(&w, 2) == 0 {
            break;
        }
        closest = closest.min(dist(&w));
        if closest < start {
            break;
        }
    }
    assert!(
        closest < start,
        "a chaser came closer: {start} -> {closest}"
    );

    // The heat gone, the chasers drop back to patrol at cruising speed.
    w.score.heat = 0;
    w.score.level = 0;
    w.step(TickInput::default());
    assert_eq!(cops(&w, 2), 0);
    // A chaser that has stopped and put its cop out is parked, not released.
    assert!(cops(&w, 1) >= 1 && cops(&w, 1) <= patrol);
    assert!(w.traffic.stat_cops_released >= 1);
    assert_eq!(w.traffic.n_cop_chasing, 0);
}

#[test]
fn patrol_cars_stand_idle_on_their_routes_until_a_wanted_level() {
    // The original (DOSBox-X, NYC): a car on every 0xff route from the start,
    // none moving for the 21 s watched, kept wherever the player is.
    let mut w = city_world(FAR_STATION, south(28, 28));
    let routes = w
        .map
        .cmp()
        .routes
        .iter()
        .filter(|r| r.kind == 0xff && !r.nodes.is_empty())
        .count();
    let idle = |w: &World| {
        w.traffic.cars[..w.traffic.n]
            .iter()
            .filter(|c| c.cop == 1 && c.resident)
            .map(|c| (c.x, c.y))
            .collect::<Vec<_>>()
    };
    assert_eq!(idle(&w).len(), routes, "one patrol car per route");
    let before = idle(&w);
    run(&mut w, Buttons::NONE, 500);
    let after = idle(&w);
    assert_eq!(before, after, "they stand still");
}

#[test]
fn a_reinforcement_leaves_the_police_station_once_the_countdown_runs_out() {
    use ppc_sim::traffic::COP_COUNTDOWN_FOOT;
    let station = (44, 44);
    let mut w = city_world(station, south(28, 28));
    w.score.force_level(4);
    let mut made_at = None;
    for t in 0..COP_COUNTDOWN_FOOT + 20 {
        w.step(TickInput::default());
        if w.traffic.stat_cops_made > 0 {
            made_at = Some(t);
            break;
        }
    }
    let t = made_at.expect("a reinforcement was made");
    assert!(
        t >= COP_COUNTDOWN_FOOT - 2,
        "on foot the countdown is {COP_COUNTDOWN_FOOT} ticks: made at {t}"
    );
    // The new car chases from a road within six blocks of the station.
    let new = w.traffic.cars[..w.traffic.n]
        .iter()
        .filter(|c| !c.done && c.cop == 2)
        .max_by_key(|c| c.serial)
        .unwrap();
    let (bx, by) = new.block();
    let (sx, sy) = (i32::from(station.0), i32::from(station.1));
    assert!(
        (bx - sx).abs() <= 6 && (by - sy).abs() <= 6,
        "placed at ({bx},{by}), station ({sx},{sy})"
    );
    assert_eq!(w.traffic.n_cop_chasing, cops(&w, 2) as i32);
}

#[test]
fn with_no_station_near_a_reinforcement_comes_from_just_outside_the_view() {
    use ppc_sim::traffic::COP_COUNTDOWN_FOOT;
    let mut w = city_world(FAR_STATION, south(28, 28));
    w.score.force_level(4);
    for _ in 0..COP_COUNTDOWN_FOOT + 5 {
        w.step(TickInput::default());
        if w.traffic.stat_cops_made > 0 {
            break;
        }
    }
    assert_eq!(w.traffic.stat_cops_made, 1, "a reinforcement was made");
    let new = w.traffic.cars[..w.traffic.n]
        .iter()
        .filter(|c| !c.done && c.cop == 2)
        .max_by_key(|c| c.serial)
        .unwrap();
    let serial = new.serial;
    let (bx, by) = new.block();
    let ring = (bx - 28).abs().max((by - 28).abs());
    assert_eq!(ring, w.traffic.view_blocks + 6, "placed at ({bx},{by})");
    // The same reinforcement stays in the chase until it reaches him and
    // puts its driver out.
    for _ in 0..200 {
        // The first cop, already there, would shoot him before it arrives.
        w.health = 100;
        w.step(TickInput::default());
        let car = w.traffic.cars[..w.traffic.n]
            .iter()
            .find(|c| !c.done && c.serial == serial)
            .expect("the reinforcement is still there");
        if car.abandoned {
            let (bx, by) = car.block();
            assert!((bx - 28).abs() <= 4 && (by - 28).abs() <= 4, "({bx},{by})");
            return;
        }
        assert_eq!(car.cop, 2, "the reinforcement is still chasing");
    }
}

#[test]
fn roadblock_cops_fire_pistols_at_three_heads_and_machine_guns_at_four() {
    for (level, gun) in [(3, 0u8), (4, 2u8)] {
        let mut w = city_world(FAR_STATION, south(28, 28));
        w.peds.clear();
        w.score.force_level(level);
        w.step(TickInput::default());
        let posted: Vec<u8> = w
            .peds
            .p
            .iter()
            .filter(|p| p.alive && p.cop)
            .map(|p| p.weapon)
            .collect();
        assert!(!posted.is_empty(), "level {level}: cops are posted");
        assert!(
            posted.iter().all(|&g| g == gun),
            "level {level}: {posted:?}"
        );
    }
}

#[test]
fn wanted_level_three_puts_up_roadblocks_with_posted_cops_until_the_heat_is_dropped() {
    use ppc_sim::script_world::ScriptWorld;
    use ppc_sim::traffic::ROADBLOCK_TICKS;
    let mut w = city_world(FAR_STATION, south(28, 28));
    w.peds.clear();
    w.score.force_level(2);
    run(&mut w, Buttons::NONE, 50);
    assert_eq!(w.traffic.stat_roadblocks, 0, "none below level 3");
    assert_eq!(w.traffic.rb_zone, -1);

    w.score.force_level(3);
    w.step(TickInput::default());
    assert_eq!(w.traffic.stat_roadblocks, 1);
    assert_eq!(w.traffic.rb_zone, 0, "the district holding the player");
    assert!(w.peds.cops_out() >= 1, "cops are posted at the roadblock");
    let blocks = cops(&w, 4);
    assert!(blocks >= 2, "cars across the exits: {blocks}");
    // Two lanes each: a car across one, a pair of barriers in the other.
    assert_eq!(w.barricades.standing(), 2 * blocks);
    for c in w.traffic.live().filter(|c| c.cop == 4) {
        let near = |b: &&ppc_sim::barricades::Barricade| {
            (b.x - c.x).abs().max((b.y - c.y).abs()) < 48 << 16
        };
        let along_x = c.face & 127 == 64;
        for b in w.barricades.b.iter().filter(near) {
            // Beside it across the road, not up the road from it.
            let (up, over) = if along_x {
                (b.y - c.y, b.x - c.x)
            } else {
                (b.x - c.x, b.y - c.y)
            };
            assert!(up.abs() < 8 << 16 && over.abs() > 16 << 16, "{up} {over}");
        }
    }

    // The cars stand across the road, eighteen blocks out, and stay there.
    let across = |w: &World| -> Vec<(i32, i32)> {
        w.traffic.cars[..w.traffic.n]
            .iter()
            .filter(|c| !c.done && c.cop == 4)
            .map(|c| c.block())
            .collect()
    };
    let placed = across(&w);
    for &(bx, by) in &placed {
        assert_eq!((bx - 28).abs().max((by - 28).abs()), 18, "({bx},{by})");
    }
    run(&mut w, Buttons::NONE, 100);
    assert_eq!(across(&w), placed, "a roadblock does not drive off");

    // Renewed every ROADBLOCK_TICKS while the player stays in the
    // district, the old cars making way for the new.
    run(&mut w, Buttons::NONE, ROADBLOCK_TICKS as u32 - 99);
    assert_eq!(w.traffic.stat_roadblocks, 2);
    assert!(cops(&w, 4) <= 4, "no pile-up: {}", cops(&w, 4));

    // DROP_WANTED_LEVEL: the heat, the chase and the roadblocks go.
    w.drop_wanted_level();
    assert_eq!(w.traffic.rb_zone, -1);
    assert_eq!(w.traffic.wanted, 0);
    assert_eq!(cops(&w, 4), 0, "the roadblock cars are gone");
    w.step(TickInput::default());
    assert_eq!(w.barricades.standing(), 0, "and their barriers");
    assert_eq!(cops(&w, 2), 0, "the chasers are recalled or dropped");
    w.step(TickInput::default());
    assert_eq!(w.score.level, 0);
    assert_eq!(cops(&w, 2), 0);
}

// ---- The chase closes in: the stop beside him and the cut-off (AmiGTA1) ----

/// A bare fleet on the grid city (no traffic of its own) with one patrol car
/// at block `(bx, by)` facing `face`; returns the map, the car table, the
/// fleet and the car's slot.
fn chase_fleet(bx: i32, by: i32, face: i32) -> (SimMap, Vec<CarInfo>, ppc_sim::traffic::Traffic) {
    use ppc_sim::traffic::Traffic;
    let map = SimMap::new(grid_city(FAR_STATION), WallTiles::gta(1));
    let cars = vec![saloon(), cop_car()];
    let mut t = Traffic::new(&map, 7);
    t.set_view(SimView::GAME);
    t.fleet_cap = 0;
    assert!(t.cop_place(&map, &cars, bx, by, 2, face, 1).is_some());
    (map, cars, t)
}

const fn centre(b: i32) -> i64 {
    ((b * 32 + 16) as i64) << 16
}

/// The police car (model record 1 of [`chase_fleet`]'s table).
fn the_cop(t: &ppc_sim::traffic::Traffic) -> &ppc_sim::traffic::Car {
    t.cars[..t.n]
        .iter()
        .find(|c| !c.done && c.model == 1)
        .expect("a police car")
}

/// Drive the player (in a car, wanted) from `(x, y)` by `(vx, vy)` 16.16 px a
/// tick for up to `ticks`, until a cop gets out; returns the tick, his
/// position then and the car the cop left.
fn chase_until_out(
    map: &SimMap,
    cars: &[CarInfo],
    t: &mut ppc_sim::traffic::Traffic,
    (mut x, mut y): (i64, i64),
    (vx, vy): (i64, i64),
    ticks: u32,
) -> Option<(u32, i64, i64, ppc_sim::traffic::Car)> {
    t.set_wanted(1, true);
    let speed = vx.abs().max(vy.abs());
    t.set_player(true, x, y, speed, 2, 16);
    for k in 1..=ticks {
        x += vx;
        y += vy;
        t.set_player(true, x, y, speed, 2, 16);
        t.step(map, cars, x, y);
        if t.take_cop_out().is_some() {
            return Some((k, x, y, the_cop(t).clone()));
        }
    }
    None
}

#[test]
fn a_chasing_cop_passes_a_player_rolling_slowly_and_stops_across_his_bonnet() {
    // GTA8, the recorded chase: the car behind him in slow traffic went by in
    // the next lane and skidded to a stop slanted ahead of him.
    let (map, cars, mut t) = chase_fleet(30, 13, 64);
    let got = chase_until_out(
        &map,
        &cars,
        &mut t,
        (centre(33), centre(13)),
        (1 << 16, 0),
        400,
    );
    let (_, x, y, car) = got.expect("the cop gets out to him");
    let (dx, dy) = ((x - car.x) >> 16, (y - car.y) >> 16);
    assert_eq!(car.speed, 0, "its car has stopped");
    assert!((-160..0).contains(&dx), "it is ahead of him: {dx}");
    assert!((16..=48).contains(&dy), "in the next lane: {dy}");
    assert!(
        (64 + 16..64 + 32).contains(&car.face),
        "slanted to his side: {}",
        car.face
    );
}

#[test]
fn with_the_next_lane_taken_a_cop_stops_behind_a_player_rolling_slowly() {
    let (map, cars, mut t) = chase_fleet(30, 13, 64);
    let i = t.cop_place(&map, &cars, 35, 12, 2, 192, 1).unwrap();
    t.cars[i].model = 0;
    t.cars[i].cop = 0;
    t.cars[i].abandoned = true;
    t.cars[i].speed = 0;
    let got = chase_until_out(
        &map,
        &cars,
        &mut t,
        (centre(33), centre(13)),
        (1 << 16, 0),
        400,
    );
    let (_, x, y, car) = got.expect("the cop gets out to him");
    let (dx, dy) = ((x - car.x) >> 16, (y - car.y) >> 16);
    assert_eq!(car.speed, 0, "its car has stopped");
    assert!(
        dx > 0 && dx <= 6 * 32 && dy.abs() <= 16,
        "it stopped behind him: {dx},{dy}"
    );
}

#[test]
fn a_cop_skids_to_a_stop_beside_a_player_who_has_just_stopped() {
    // GTA8, the recorded chase: tyre marks, about two blocks short of him,
    // and the driver out half a second later.
    let (map, cars, mut t) = chase_fleet(30, 13, 64);
    t.set_wanted(1, true);
    let (x, y) = (centre(34), centre(13));
    let (mut slid, mut stopped) = (0, None);
    for k in 0..200 {
        t.set_player(true, x, y, 0, 2, 16);
        t.step(&map, &cars, x, y);
        let c = the_cop(&t);
        slid += i32::from(c.knock > 0);
        if stopped.is_none() && c.speed == 0 {
            stopped = Some((k, (x - c.x) >> 16, c.face));
        }
        if t.take_cop_out().is_some() {
            let (at, gap, face) = stopped.expect("out only once the car has stopped");
            assert!(slid >= 15, "it skidded: {slid} ticks");
            assert!((48..=80).contains(&gap), "two blocks short: {gap} px");
            assert!((face - 64).abs() >= 16, "its tail swung out: {face}");
            assert!(k - at <= 30, "out {} ticks after the stop", k - at);
            return;
        }
    }
    panic!("nobody got out");
}

/// An east-facing cop at (20, 20) on a road `rows` wide, going past a player
/// who drives west along the next row; returns the fleet after `ticks`.
fn overshoot(rows: std::ops::Range<u8>, ticks: usize) -> (ppc_sim::traffic::Traffic, i64) {
    use ppc_sim::traffic::Traffic;
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..60, 5..40);
    for x in 5..60 {
        for y in 5..40 {
            // Eastbound down to row 20, westbound below it.
            let tile = match y {
                _ if !rows.contains(&y) => BUILDING,
                ..=20 => ROAD | 0x08,
                _ => ROAD | 0x04,
            };
            b.set(x, y, 2, block(tile));
        }
    }
    let map = SimMap::new(Cmp::parse(&b.build()).unwrap(), WallTiles::gta(1));
    let cars = vec![saloon(), cop_car()];
    let mut t = Traffic::new(&map, 7);
    t.set_view(SimView::GAME);
    t.fleet_cap = 0;
    t.cop_place(&map, &cars, 20, 20, 2, 64, 1).unwrap();
    t.set_wanted(1, true);
    let (mut x, y) = (centre(19), centre(21));
    for _ in 0..ticks {
        x -= 3 << 16;
        t.set_player(true, x, y, 3 << 16, 2, 16);
        t.step(&map, &cars, x, y);
    }
    (t, x)
}

#[test]
fn a_cop_that_overshoots_skids_round_on_a_wide_road_only() {
    // GTA8, the recorded chase: it went past him and came round through about
    // half a turn, in a skid.
    let mut most = 0;
    for ticks in (5..100).step_by(5) {
        let (t, _) = overshoot(18..25, ticks);
        let c = the_cop(&t);
        most = most.max((c.face - 64) & 255);
        assert!(t.stat_cop_uturns <= 1, "it does not keep spinning");
    }
    let (t, _) = overshoot(18..25, 100);
    assert_eq!(t.stat_cop_uturns, 1);
    assert!((112..=168).contains(&most), "it came right round: {most}");
    let (t, _) = overshoot(20..22, 100);
    assert_eq!(t.stat_cop_uturns, 0, "no room on two lanes");
}

#[test]
fn the_cop_stops_within_reach_without_driving_up() {
    // Owner, in the original: a car coming to a player who sits still stops off
    // his screen and its driver walks the rest. It brakes at the 5 blocks of
    // reach, it does not close in first.
    let (map, cars, mut t) = chase_fleet(26, 13, 64);
    let got = chase_until_out(&map, &cars, &mut t, (centre(34), centre(13)), (0, 0), 600);
    let (_, x, y, car) = got.expect("the cop gets out");
    let (dx, dy) = ((x - car.x) >> 16, (y - car.y) >> 16);
    assert_eq!(car.speed, 0, "out only once its car has stopped");
    assert!(
        dx.abs() > 48 && dx.abs() <= 6 * 64 && dy.abs() <= 16,
        "it stopped short: {dx},{dy}"
    );
}

#[test]
fn a_cop_does_not_stop_for_a_man_driving_on() {
    // At 4 px a tick he is not slow: the cop chases, it does not get out.
    let (map, cars, mut t) = chase_fleet(22, 13, 64);
    let got = chase_until_out(
        &map,
        &cars,
        &mut t,
        (centre(26), centre(13)),
        (4 << 16, 0),
        150,
    );
    assert!(got.is_none(), "nobody gets out to a moving car");
}

#[test]
fn a_cop_aims_ahead_of_a_moving_player() {
    // He drives east along y = 13 at 4 px a tick; the cop, far off to the
    // north, routes to a block ahead of him, not to where he is.
    let (map, cars, mut t) = chase_fleet(36, 5, 64);
    t.set_wanted(1, true);
    let (mut x, y) = (centre(20), centre(13));
    let v = 4 << 16;
    t.set_player(true, x, y, v, 2, 16);
    let mut ahead = 0;
    for _ in 0..40 {
        x += v;
        t.set_player(true, x, y, v, 2, 16);
        t.step(&map, &cars, x, y);
        let c = the_cop(&t);
        if let Some(end) = c.path.last() {
            let lead = i32::from(end.x) - (x >> 21) as i32;
            if i32::from(end.y) == 13 && lead >= 1 {
                ahead = ahead.max(lead);
            }
        }
    }
    assert!(
        (1..=5).contains(&ahead),
        "it aims 1..4 blocks ahead of him: {ahead}"
    );
}

#[test]
fn an_oncoming_cop_takes_his_lane_and_stops_across_his_way() {
    // He drives north in the x = 13 lane; the cop comes south down x = 12,
    // five blocks ahead with no junction between. It takes his line, and
    // then stands there, not driving on into him (owner, in the original:
    // it stops where he has to swerve).
    let (map, cars, mut t) = chase_fleet(12, 22, 128);
    t.set_wanted(1, true);
    let (x, mut y) = (centre(13), centre(27));
    let v = 3 << 16;
    t.set_player(true, x, y, v, 2, 16);
    let mut took_line = false;
    let mut stopped = None;
    for _ in 0..120 {
        y -= v;
        t.set_player(true, x, y, v, 2, 16);
        t.step(&map, &cars, x, y);
        let c = the_cop(&t);
        if c.cop == 2 && c.lane_off == x {
            took_line = true;
        }
        if c.speed == 0 && c.y < y {
            stopped = Some(((y - c.y) >> 16, c.face));
            break;
        }
        // Side by side within a car's width: the bodies met.
        assert!(
            !(((c.x - x) >> 16).abs() <= 14 && ((c.y - y) >> 16).abs() <= 32),
            "it drove into him"
        );
    }
    assert!(took_line, "the oncoming cop takes his line");
    let (gap, face) = stopped.expect("it stops ahead of him");
    assert!(gap > 32, "with room to swerve: {gap} px");
    assert!((96..=160).contains(&face), "still facing south: {face}");
}

#[test]
fn an_oncoming_cop_stands_where_he_would_hit_it() {
    // The same meeting in the world: his car going north, the cop coming
    // south a lane over. It has braked to a crawl by the time he reaches it, so
    // a contact is his, into a nearly stopped police car.
    let mut w = city_world(FAR_STATION, south(13, 27));
    w.put_in_car(0, 13, 27, 0);
    // Only this cop on the road: no traffic, no patrols of the city's own.
    w.traffic.fleet_cap = 0;
    let n = w.traffic.n;
    for c in &mut w.traffic.cars[..n] {
        c.done = true;
    }
    w.drop_copcar(-1, -5, 128);
    w.score.force_level(1);
    w.drain_log();
    let mut at_contact = None;
    for _ in 0..90 {
        w.step(press(Buttons::UP));
        if w.traffic.rammed_cops > 0 {
            at_contact = w.traffic.cars[..w.traffic.n]
                .iter()
                .find(|c| !c.done && c.cop == 2)
                .map(|c| (c.face, c.speed, c.top));
            break;
        }
    }
    let (face, speed, top) = at_contact.expect("he reaches it");
    assert!((96..=160).contains(&face), "from the north: {face}");
    assert!(
        speed * 4 < top,
        "it had braked across his way: {speed} of {top}"
    );
}

#[test]
fn city_traffic_keeps_to_the_grid_roads_and_replays_the_same() {
    use ppc_sim::map::ground;
    let run_city = || {
        let mut w = city_world(FAR_STATION, south(28, 28));
        let mut hashes = Vec::new();
        for t in 0..3000u32 {
            w.step(TickInput::default());
            if t % 250 == 0 {
                hashes.push(w.hash());
                for c in w.traffic.cars[..w.traffic.n].iter().filter(|c| !c.done) {
                    let (bx, by) = c.block();
                    assert_eq!(
                        w.map.ground_type(bx, by, c.layer),
                        ground::ROAD,
                        "car {} off the road at ({bx},{by}) tick {t}",
                        c.serial
                    );
                }
            }
        }
        let odo: i64 = w.traffic.cars[..w.traffic.n].iter().map(|c| c.odo).sum();
        (hashes, odo, w.traffic.n)
    };
    let (a, odo, n) = run_city();
    assert!(n >= 4, "the city has traffic: {n} cars");
    assert!(odo > 2_000, "the fleet drove: {odo} px");
    assert_eq!(a, run_city().0, "the same run gives the same hashes");
}

/// The fire engine scene of `fire_engine_dispatches_and_extinguishes_burning_wreck`,
/// with a fire base at (12, 6), and the engine parked by the fire.
fn fire_scene() -> World {
    use ppc_formats::cmp::BlockPos;
    let mut b = CmpBuilder::new(1);
    let floor = Block {
        faces: [0, 0, 0, 0, 1],
        ..Block::default()
    };
    let mut road_s = block(ROAD);
    road_s.type_map |= 0x03;
    for x in 10..25 {
        for y in 5..40 {
            b.set(x, y, 1, floor).set(x, y, 2, road_s);
        }
    }
    let mut cmp = Cmp::parse(&b.build()).unwrap();
    cmp.locations[4][0] = BlockPos { x: 12, y: 6, z: 2 };
    let mut w = World::new(
        SimMap::new(cmp, WallTiles::gta(1)),
        vec![
            saloon(),
            CarInfo {
                model: 42,
                ..saloon()
            },
        ],
        SimView::GAME,
        south(15, 20),
    );
    w.traffic.clear();
    w.wreck_car_decl(999);
    run(&mut w, Buttons::NONE, 10);
    assert_eq!(w.service.stat_fire_sent, 1);
    w
}

#[test]
fn a_fire_engine_hoses_the_fire_knocks_down_a_ped_in_the_jet_and_goes_home() {
    use ppc_sim::service::{FireState, HOSE_REACH_PX, SPRAY_FRAMES};
    let mut w = fire_scene();
    let ser = w.service.eng[0].car_serial;
    let (fx, fy) = (w.service.eng[0].fire_x, w.service.eng[0].fire_y);
    {
        let c = w.traffic.car_mut(ser).unwrap();
        c.x = fx;
        c.y = fy - (3 << 21);
        c.arrived = true;
    }
    w.step(TickInput::default());
    assert_eq!(w.service.eng[0].state, FireState::Spraying);
    let target = w.service.eng[0].target_serial;
    let burning = |w: &mut World| w.traffic.car_mut(target).unwrap().fire_ticks;
    let left = burning(&mut w);
    assert!(
        left > SPRAY_FRAMES,
        "it would burn longer than the hose sprays: {left}"
    );

    // The jet: a puff every 18 px from the engine towards the fire, the
    // last one its end.
    let jets = w.service.water_jets(&w.traffic);
    assert!(jets.len() >= 2, "{jets:?}");
    assert!(jets.last().unwrap().end);
    assert!(jets[..jets.len() - 1].iter().all(|j| !j.end));
    let (cx, cy, cl, _, _) = w.traffic.find_car(ser).unwrap();
    for j in &jets {
        assert_eq!(j.layer, cl);
        assert!(j.y > cy, "it sprays south, at the fire");
        assert!(((j.x - cx).abs() + (j.y - cy).abs()) >> 16 <= HOSE_REACH_PX);
    }

    // A ped 48 px down the jet is knocked off his feet.
    let g = w.peds.spawn_mission(cx, cy + (48 << 16), cl, 0).unwrap();
    // Fleet aging takes one tick, then the hose takes four. The final
    // tick of this fire must still be credited to the engine.
    w.traffic.car_mut(target).unwrap().fire_ticks = 6;
    w.step(TickInput::default());
    let p = w.peds.p.iter().find(|p| p.serial == g).unwrap();
    assert!(p.fall > 0, "the water knocked him down");

    // Done spraying, it drives for its base; once out of sight it is gone.
    run(&mut w, Buttons::NONE, SPRAY_FRAMES as u32);
    assert_eq!(w.service.eng[0].state, FireState::Leaving);
    assert_eq!(burning(&mut w), 0, "the hose put the fire out");
    assert_eq!(w.service.stat_fires_out, 1, "the engine gets credit once");
    assert!(w.service.water_jets(&w.traffic).is_empty());
    w.traffic.car_mut(ser).unwrap().y += 60 << 21;
    run(&mut w, Buttons::NONE, 2);
    assert_eq!(w.service.eng[0].state, FireState::Idle);
    assert!(w.traffic.find_car(ser).is_none());
}

#[test]
fn a_wrecked_fire_engine_is_called_off_and_the_fire_is_not_sent_for_again() {
    use ppc_sim::service::FireState;
    let mut w = fire_scene();
    let ser = w.service.eng[0].car_serial;
    let target = w.service.eng[0].target_serial;
    assert!(w.traffic.write_off(ser));
    run(&mut w, Buttons::NONE, 30);
    assert!(w.traffic.find_car(ser).is_none_or(|c| c.4), "wrecked");
    assert_eq!(w.service.eng[0].state, FireState::Idle);
    assert!(w.service.seen_fires.contains(&target), "remembered");
    // The burning engine is a fire of its own, and the next engine is sent
    // to it, not to the first fire again.
    run(&mut w, Buttons::NONE, 60);
    let sent: Vec<u64> = w
        .service
        .eng
        .iter()
        .filter(|e| e.state != FireState::Idle)
        .map(|e| e.target_serial)
        .collect();
    assert_eq!(sent, [ser], "{sent:?}");
    assert_eq!(w.service.stat_fire_sent, 2);
}

#[test]
fn an_ambulance_is_called_off_when_wrecked_or_when_its_body_is_gone() {
    use ppc_sim::service::AmbState;
    let mut b = CmpBuilder::new(1);
    let floor = Block {
        faces: [0, 0, 0, 0, 1],
        ..Block::default()
    };
    let mut road_s = block(ROAD);
    road_s.type_map |= 0x03;
    for x in 10..25 {
        for y in 5..40 {
            b.set(x, y, 1, floor).set(x, y, 2, road_s);
        }
    }
    let mut cmp = Cmp::parse(&b.build()).unwrap();
    // The hospital at the far end of the street, so the ambulance is a
    // while on its way.
    cmp.locations[1][0] = ppc_formats::cmp::BlockPos { x: 20, y: 38, z: 2 };
    let mut w = World::new(
        SimMap::new(cmp, WallTiles::gta(1)),
        vec![
            saloon(),
            CarInfo {
                model: 5,
                ..saloon()
            },
        ],
        SimView::GAME,
        south(15, 12),
    );
    w.peds.clear();
    let dispatch = |w: &mut World| {
        let sent = w.service.stat_amb_sent;
        for _ in 0..20 {
            w.step(TickInput::default());
            if w.service.stat_amb_sent > sent {
                break;
            }
        }
        let a = w
            .service
            .amb
            .iter()
            .position(|a| a.state == AmbState::ToScene);
        a.expect("an ambulance on its way")
    };
    w.kill_ped_decl(999);
    let a = dispatch(&mut w);
    let ser = w.service.amb[a].car_serial;
    assert!(w.traffic.write_off(ser));
    run(&mut w, Buttons::NONE, 30);
    // Called off once it blew up, and a fresh one sent for the same body.
    assert!(w.traffic.find_car(ser).is_none_or(|c| c.4), "wrecked");
    assert_eq!(w.service.stat_amb_sent, 2);
    let a = w
        .service
        .amb
        .iter()
        .position(|a| a.state == AmbState::ToScene)
        .unwrap();
    assert_ne!(w.service.amb[a].car_serial, ser);

    // Its body is cleared away before it gets there.
    let body = w.service.amb[a].body_slot as usize;
    w.peds.p[body] = Default::default();
    run(&mut w, Buttons::NONE, 2);
    assert_eq!(
        w.service.amb[a].state,
        AmbState::Idle,
        "no body: called off"
    );
}

/// `rail_loop` with pavement (on a floor) along the outside of both
/// station rows, so a rider can get off there.
fn rail_loop_with_platforms() -> CmpBuilder {
    let mut b = rail_loop();
    let floor = Block {
        faces: [0, 0, 0, 0, 1],
        ..Block::default()
    };
    for x in 15..=35 {
        for y in [9, 21] {
            b.set(x, y, 1, floor).set(x, y, 2, block(PAVEMENT));
        }
    }
    b
}

fn wait_for_stop(w: &mut World, ticks: u32) -> bool {
    for _ in 0..ticks {
        w.step(TickInput::default());
        if w.drain_log().iter().any(|l| l.text.contains("stops at")) {
            return true;
        }
    }
    false
}

#[test]
fn the_player_boards_hijacks_drives_hands_back_and_gets_off_a_train() {
    let b = rail_loop_with_platforms();
    let mut w = world(&b, south(25, 9));
    // Wait at the platform's edge for the train to stop beside him.
    w.player.y = (9 * 32 + 30) << 16;
    let mut boarded = false;
    for _ in 0..30 {
        if !wait_for_stop(&mut w, 2_000) {
            break;
        }
        w.step(press(Buttons::ENTER));
        if matches!(w.doing, Doing::Riding(_)) {
            boarded = true;
            break;
        }
    }
    assert!(boarded, "he boarded a stopped train");
    let Doing::Riding(t) = w.doing else {
        unreachable!()
    };
    assert_eq!(w.trains.rider, Some(t));
    let carried = |w: &World| {
        let (x, y, l) = w.trains.rider_spot(t);
        let d = ((i64::from(w.player.x) - x).abs() + (i64::from(w.player.y) - y).abs()) >> 16;
        assert!(
            d <= 8 && w.player.layer == l,
            "carried: {d} px from the rider's spot"
        );
    };
    carried(&w);

    // FIRE takes the controls; up drives it forward.
    w.step(press(Buttons::FIRE));
    run(&mut w, Buttons::NONE, 2);
    assert!(w.trains.trains[t].driven);
    assert!(w.score.level > 0 || w.drain_log().iter().any(|l| l.text.contains("hijacked")));
    let s0 = w.trains.trains[t].s;
    run(&mut w, Buttons::UP, 200);
    assert!(w.trains.trains[t].speed > 0);
    assert_ne!(w.trains.trains[t].s, s0, "it moved");
    carried(&w);

    // Down brakes it to a stop.
    let mut stopped = false;
    for _ in 0..600 {
        w.step(press(Buttons::DOWN));
        if w.trains.trains[t].speed == 0 {
            stopped = true;
            break;
        }
    }
    assert!(stopped, "it braked to a stop");

    // FIRE again hands it back; it runs on to a station, where he steps
    // off onto the platform.
    w.step(press(Buttons::FIRE));
    run(&mut w, Buttons::NONE, 2);
    assert!(!w.trains.trains[t].driven);
    let mut off = false;
    for _ in 0..4 {
        assert!(wait_for_stop(&mut w, 6_000), "it stopped at a station");
        w.step(press(Buttons::ENTER));
        if w.doing == Doing::OnFoot {
            off = true;
            break;
        }
    }
    assert!(off, "he got off at a platform");
    assert_eq!(w.trains.rider, None);
    // 14 px to the platform's side of where he rode.
    let (x, y, _) = w.trains.rider_spot(t);
    let d = ((i64::from(w.player.x) - x).abs() + (i64::from(w.player.y) - y).abs()) >> 16;
    assert!((13..=15).contains(&d), "{d} px from his seat");
}

#[test]
fn a_train_runs_down_the_player_a_ped_and_dents_a_car_on_its_line() {
    let b = rail_loop();
    // A ped then a car ahead of the train on the north line (it sets off
    // east from (27, 10)), the player on the south one.
    let mut w = world(&b, south(30, 20));
    let rail_y = (10 * 32 + 16) << 16;
    let ped = w
        .peds
        .spawn_mission((31 * 32 + 16) << 16, rail_y, 2, 0)
        .unwrap();
    let car = w
        .traffic
        .abandon(&w.cars, 0, (36 * 32 + 16) << 16, rail_y, 64, 2, -1, 0)
        .unwrap();
    let (mut hit_car, mut ped_dead, mut ran_over, mut wasted) = (false, false, false, false);
    for _ in 0..12_000 {
        w.step(TickInput::default());
        for l in w.drain_log() {
            hit_car |= l.text.starts_with("train: hit a car");
            ped_dead |= l.text.starts_with("train: ran over ped");
            ran_over |= l.text == "train: ran the player over";
            wasted |= l.text == "player: wasted";
        }
        if ran_over {
            break;
        }
    }
    assert!(hit_car, "it hit the car");
    let (_, _, _, damage, _) = w.traffic.find_car(car).unwrap_or((0, 0, 0, 100, true));
    assert!(damage >= 20, "dented by 20 a hit: {damage}");
    assert!(ped_dead, "it ran the ped over");
    assert!(
        w.peds.p.iter().any(|p| p.serial == ped && p.corpse),
        "the ped lies dead"
    );
    assert!(ran_over, "it ran the player over");
    assert!(wasted, "and wasted him");
}

#[test]
fn wreck_a_train_leaves_burnt_carriages_and_puts_the_rider_on_foot() {
    use ppc_sim::script_world::ScriptWorld;
    let b = rail_loop_with_platforms();
    let train_car = CarInfo { model: 11, ..bus() };
    let cmp = Cmp::parse(&b.build()).unwrap();
    let mut w = World::new(
        SimMap::new(cmp, WallTiles::gta(1)),
        vec![saloon(), bus(), train_car],
        SimView::GAME,
        south(25, 9),
    );
    w.traffic.clear();
    run(&mut w, Buttons::NONE, 100);
    // He is put aboard, as a boarding would.
    w.trains.rider = Some(0);
    w.doing = Doing::Riding(0);
    assert_eq!(w.player_train(), Some(0));
    let n = w.trains.trains[0].carriages();
    w.wreck_train(0);
    let t = &w.trains.trains[0];
    assert!(t.wrecked && !t.driven && t.speed == 0);
    assert_eq!(w.trains.rider, None);
    assert_eq!(w.doing, Doing::OnFoot);
    let wrecks = |w: &World| {
        w.traffic.cars[..w.traffic.n]
            .iter()
            .filter(|c| !c.done && c.model == 2 && c.damage >= ppc_sim::cars::WRECKED)
            .count()
    };
    assert_eq!(wrecks(&w), n, "a write-off for each carriage");
    assert!(w.carriages().is_empty(), "nothing left to draw as a train");
    // Wrecked trains neither move nor take riders, and a second wreck is a
    // no-op.
    let s = w.trains.trains[0].s;
    run(&mut w, Buttons::NONE, 100);
    assert_eq!(w.trains.trains[0].s, s);
    let burnt = w.traffic.cars[..w.traffic.n]
        .iter()
        .filter(|c| !c.done && c.model == 2 && c.wrecked)
        .count();
    assert_eq!(burnt, n, "the write-offs burn out");
    let (x, y, l) = w.trains.rider_spot(0);
    assert_eq!(w.trains.board(x, y, l, 64), None);
    assert!(!w.trains.hijack(0));
    w.wreck_train(0);
    assert_eq!(wrecks(&w), n, "a second wreck adds nothing");
}

#[test]
fn trace_lines_follow_the_oracle_formats() {
    // On foot: AmiGTA1's walktrace.c.
    let b = rail_loop();
    let mut w = world(&b, south(5, 5));
    w.step(TickInput::default());
    let line = replay::trace_line(&w);
    let f: Vec<&str> = line.split(' ').collect();
    assert_eq!(f[0], "t");
    assert_eq!(f[1], w.tick.to_string());
    assert_eq!(f[2..4], ["x", &format!("{:08x}", w.player.x as u32)[..]]);
    assert_eq!(f[4..6], ["y", &format!("{:08x}", w.player.y as u32)[..]]);
    assert_eq!(f[6..8], ["z", &w.player.layer.to_string()[..]]);
    assert_eq!(f[f.len() - 2], "g");
    // The trains: one `| s speed state sub door lead` group each.
    let r = ppc_sim::trains::trace_line(7, &w.trains);
    assert!(r.starts_with("r 7 | "), "{r}");
    assert_eq!(r.matches(" | ").count(), w.trains.trains.len());
    let t = &w.trains.trains[0];
    let group = format!(" | {} {} {} {} {} ", t.s, t.speed, t.state, t.sub, t.door);
    assert!(r.contains(&group), "{r}");

    // At the wheel: drivetrace.c.
    let mut s = CmpBuilder::new(1);
    street(&mut s, 5..20, 5..20);
    let mut w = world(&s, south(10, 10));
    w.put_in_car(0, 10, 10, 128);
    w.step(press(Buttons::UP));
    let line = replay::trace_line(&w);
    let d = w.driven.as_ref().unwrap();
    assert!(
        line.starts_with(&format!("c {} x {} y {} v ", w.tick, d.veh.x, d.veh.y)),
        "{line}"
    );
    assert!(line.ends_with(&format!(" d {}", d.veh.damage)), "{line}");
    assert_eq!(line.split(' ').count(), 24);

    // The fleet and the ped pool.
    let mut w = city_world(FAR_STATION, south(28, 28));
    w.step(TickInput::default());
    let fleet: Vec<String> = w.traffic.trace_lines(9).collect();
    assert_eq!(fleet.len(), w.traffic.n);
    let c = &w.traffic.cars[0];
    assert_eq!(
        fleet[0],
        format!(
            "f 9 0 {} {} {} {} {} {} {} {} {} {}",
            c.serial,
            c.x,
            c.y,
            c.layer,
            c.face,
            c.angle,
            c.speed,
            c.model,
            c.damage,
            u8::from(c.wrecked)
        )
    );
    let peds = w.peds.trace_lines(9);
    assert_eq!(peds.len(), w.peds.p.iter().filter(|p| p.alive).count());
    assert!(
        peds.iter()
            .all(|l| l.starts_with("p 9 ") && l.split(' ').count() == 17)
    );
}

#[test]
fn a_report_prints_its_log_then_its_hashes() {
    use ppc_sim::world::LogLine;
    let report = replay::Report {
        ticks: 60,
        hashes: vec![(25, 0xab), (50, 0x0123_4567_89ab_cdef)],
        log: vec![
            LogLine {
                tick: 5,
                text: "hello".into(),
            },
            LogLine {
                tick: 123_456,
                text: "world".into(),
            },
        ],
        failures: vec![],
    };
    assert_eq!(
        report.to_text(),
        "[     5] hello\n[123456] world\nhash 25 00000000000000ab\nhash 50 0123456789abcdef\n"
    );
    assert_eq!(replay::Report::default().to_text(), "");
}

#[test]
fn run_bytes_plays_a_script_from_file_contents_and_names_what_is_wrong() {
    use ppc_formats::style::StyleBuilder;
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..30, 5..30);
    let cmp = b.build();
    let mut sb = StyleBuilder::new();
    sb.add_car(saloon());
    let style = sb.build().unwrap();
    let ini = b"[1]\nT, 22, nyc.cmp, 0,\n1 1\n2 1 (15,15,2) PLAYER 1 256\n-1\n-1\n";
    let opts = RunOptions {
        ticks: Some(60),
        hash_every: Some(20),
    };
    let script = "0 1 0 30\n";
    let a = replay::run_bytes(&cmp, &style, ini, 1, true, script, opts).unwrap();
    assert_eq!(a.ticks, 60);
    let ticks: Vec<u32> = a.hashes.iter().map(|h| h.0).collect();
    assert_eq!(ticks, [0, 20, 40, 60]);
    assert!(a.failures.is_empty());
    let b2 = replay::run_bytes(&cmp, &style, ini, 1, true, script, opts).unwrap();
    assert_eq!(a, b2, "the same bytes, the same run");
    assert_eq!(a.to_text(), b2.to_text());

    let err = |r: Result<replay::Report, String>| r.unwrap_err();
    assert!(
        err(replay::run_bytes(&cmp, &style, ini, 2, true, script, opts)).contains("no section [2]")
    );
    assert!(
        !err(replay::run_bytes(
            &cmp,
            &style,
            ini,
            1,
            true,
            "bogus words\n",
            opts
        ))
        .is_empty()
    );
    assert!(
        !err(replay::run_bytes(
            b"not a map",
            &style,
            ini,
            1,
            true,
            script,
            opts
        ))
        .is_empty()
    );
    assert!(
        !err(replay::run_bytes(
            &cmp,
            b"not a style",
            ini,
            1,
            true,
            script,
            opts
        ))
        .is_empty()
    );
}

/// The car table with a model car (style model 47) as record 2.
fn model_car_world(b: &CmpBuilder, start: Start) -> World {
    let cmp = Cmp::parse(&b.build()).unwrap();
    let model_car = CarInfo {
        width: 16,
        length: 24,
        model: 47,
        ..saloon()
    };
    let mut w = World::new(
        SimMap::new(cmp, WallTiles::gta(1)),
        vec![saloon(), bus(), model_car],
        SimView::GAME,
        start,
    );
    w.drain_log();
    w
}

/// [202]'s RC frenzy, cut down: one model car, a `DAMAGE_TRIG` three
/// blocks south of his car (paying 1000), and `RETURN_CONTROL` paying 500.
fn model_car_scene() -> World {
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         5 (15,15,4) DUMMY 0 0\n40 (15,18,4) DAMAGE_TRIG 30 1\n-1\n\
         9 ENABLE 40 0 0 0 0\n\
         10 START_MODEL 5 11 0 -1 1\n11 DO_MODEL 10 -1 20 -1 0\n\
         20 RETURN_CONTROL 10 21 0 0 500\n21 DONOWT 0 0 0 0 0\n\
         30 DISABLE 40 0 0 0 0\n31 ARROW_OFF 0 -1 0 0 1000\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..40);
    let mut w = model_car_world(&b, south(14, 15));
    w.load_section(section);
    assert!(w.start_mission());
    w.put_in_car(0, 15, 15, 128);
    w.drain_log();
    w
}

/// Step until the log says `text`.
fn run_until(w: &mut World, b: Buttons, text: &str, most: u32) {
    for _ in 0..most {
        w.step(press(b));
        if log_has(w, text) {
            return;
        }
    }
    panic!("no '{text}' in {most} ticks");
}

#[test]
fn the_model_car_drives_off_from_under_his_car_goes_off_and_he_is_back_in_it() {
    let mut w = model_car_scene();
    run_until(&mut w, Buttons::NONE, "model car: his car", 20);
    let van = *w.model_car.as_ref().unwrap();
    let d = w.driven.as_ref().unwrap();
    assert_eq!(d.veh.model, 2, "at the wheel of the model car");
    assert_eq!(
        (d.veh.ox >> 21, d.veh.oy >> 21),
        (15, 15),
        "made where his car is"
    );
    let parked = w.traffic.standing().find(|c| c.serial == van.van).unwrap();
    assert!(parked.locked && parked.model == 0, "his car waits, locked");
    // A checkpoint mid-session restores it.
    let saved = w.checkpoint().unwrap();
    let mut again = model_car_scene();
    again.restore_checkpoint(&saved).unwrap();
    assert_eq!(again.model_car, w.model_car);
    assert_eq!(again.hash(), w.hash());
    // It drives clear of his car, south into the DAMAGE_TRIG's square.
    let mut ticks = 0;
    while w.driven.as_ref().unwrap().veh.oy >> 21 < 18 {
        run(&mut w, Buttons::UP, 1);
        ticks += 1;
        assert!(ticks < 300, "the model car never got there");
    }
    assert!(w.model_car.unwrap().clear);
    w.drain_log();
    // Fire: it goes off, and he is in his own car with the camera on the wreck.
    let before = w.score.score;
    w.step(press(Buttons::FIRE));
    let log: Vec<_> = w.drain_log().into_iter().map(|l| l.text).collect();
    assert!(log.iter().any(|l| l.contains("went off")), "{log:?}");
    assert!(log.iter().any(|l| l.contains("back in his own car")));
    let d = w.driven.as_ref().unwrap();
    assert_eq!((d.veh.model, d.serial), (0, van.van));
    assert!(
        w.traffic.standing().any(|c| c.model == 2 && c.wrecked),
        "the wreck stays"
    );
    // He waits while the camera is on the wreck: his car does not move.
    let at = (d.veh.ox, d.veh.oy);
    run(&mut w, Buttons::UP, 20);
    let d = w.driven.as_ref().unwrap();
    assert_eq!((d.veh.ox, d.veh.oy), at, "inputs held");
    assert_eq!(w.model_car.unwrap().state, ModelState::Watching);
    // The wreck in the square sets off the DAMAGE_TRIG; with no car left
    // DO_MODEL takes p3 and RETURN_CONTROL pays.
    run_until(&mut w, Buttons::NONE, "model car: control returned", 400);
    assert!(w.model_car.is_none());
    run(&mut w, Buttons::NONE, 5);
    assert!(
        w.score.score - before >= 1500,
        "{} paid",
        w.score.score - before
    );
    assert!(
        !w.traffic.standing().any(|c| c.serial == van.van),
        "he has it"
    );
    run(&mut w, Buttons::UP, 20);
    assert_ne!(w.driven.as_ref().unwrap().veh.oy, at.1, "he drives again");
}

#[test]
fn enter_in_the_model_car_ends_the_session_with_him_out_of_his_own_car() {
    let mut w = model_car_scene();
    run_until(&mut w, Buttons::NONE, "model car: his car", 20);
    let van = w.model_car.unwrap().van;
    run(&mut w, Buttons::UP, 30);
    run(&mut w, Buttons::NONE, 40);
    let model_at = w.driven.as_ref().unwrap().veh.oy;
    w.step(press(Buttons::ENTER));
    assert!(log_has(&mut w, "model car: he got out"));
    assert!(matches!(w.doing, Doing::Exiting(_)), "{:?}", w.doing);
    run_until(&mut w, Buttons::NONE, "model car: control returned", 20);
    run(&mut w, Buttons::NONE, 40);
    assert_eq!(w.doing, Doing::OnFoot);
    assert_eq!((w.player.y >> 21), 15, "by his own car");
    let parked = w.traffic.standing().find(|c| c.serial == van).unwrap();
    assert!(!parked.locked, "unlocked again");
    assert!(
        w.traffic
            .standing()
            .any(|c| c.model == 2 && !c.wrecked && c.y == model_at),
        "the model car stays where it stopped"
    );
}

#[test]
fn drop_offs_and_the_red_arrow_survive_a_checkpoint() {
    // [2]'s bag job's drop-off, put down where he stands, and [1]'s
    // `8130 RED_ARROW 304`.
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        241 (768,640,192) FUTURE 47 0\n304 (1600,640,256) TARGET 0 0\n-1\n\
        1 DROP_ON 241 0 0 0 0\n2 RED_ARROW 304 0 0 0 0\n\
        3 GOTO_DROPOFF 241 4 5 56 900\n4 DONOWT 0 0 0 0 0\n5 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let b = CmpBuilder::new(1);
    let fresh = || world(&b, south(12, 10));
    let mut w = fresh();
    w.load_section(section);
    assert!(w.start_mission());
    let mut vm = w.mission.take().unwrap();
    vm.run_frame(&mut w);
    vm.run_frame(&mut w);
    assert_eq!(vm.drops.len(), 1);
    assert_eq!(vm.drops[0].at[..2], [800, 672], "half a block in");
    assert!(vm.red_arrow.is_some());
    w.mission = Some(vm);
    let mut restored = fresh();
    restored
        .restore_checkpoint(&w.checkpoint().unwrap())
        .unwrap();
    assert_eq!(w.hash(), restored.hash());
    let vm = restored.mission.as_ref().unwrap();
    assert_eq!(vm.drops, w.mission.as_ref().unwrap().drops);
    assert_eq!(vm.red_arrow, w.mission.as_ref().unwrap().red_arrow);
    // He stands on block (12, 10), the drop-off's: reached on the 8th look.
    for w in [&mut w, &mut restored] {
        let mut vm = w.mission.take().unwrap();
        for _ in 0..8 {
            vm.run_frame(w);
        }
        assert_eq!(vm.running()[0].1, 4);
        assert_eq!(w.score.score, 900);
    }
}

#[test]
fn kill_car_takes_the_parked_car_out_of_the_world_and_it_counts_as_gone() {
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        277 1 (14,10,3) PARKED 1 0\n-1\n\
        1 KILL_CAR 277 0 0 0 0\n2 IS_GOAL_DEAD 277 3 2 0 25\n3 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let b = CmpBuilder::new(1);
    let mut w = world(&b, south(12, 10));
    w.load_section(section);
    assert!(w.start_mission());
    let mut vm = w.mission.take().unwrap();
    let car = vm.cars[0];
    assert!(w.traffic.find_car(car).is_some());
    vm.run_frame(&mut w);
    assert!(w.traffic.find_car(car).is_none());
    vm.run_frame(&mut w);
    assert_eq!(vm.running()[0].1, 3);
    assert_eq!(w.score.score, 25);
}

#[test]
fn place_at_resets_stale_resident_locked_and_invuln_flags() {
    use ppc_sim::traffic::Traffic;

    let map = SimMap::new(grid_city(FAR_STATION), WallTiles::gta(1));
    let cars = vec![saloon()];
    let mut t = Traffic::new(&map, 1);
    t.set_view(SimView::GAME);
    t.fleet_cap = 20;
    t.park(&map, &cars, 28, 28, 8, 5);
    assert!(t.n >= 2);
    let idx = t.n - 1;
    t.cars[idx].resident = true;
    t.cars[idx].locked = true;
    t.cars[idx].invuln = true;
    t.cars[idx].swap = 1;
    t.cars[idx].cruise = 2;
    t.cars[idx].done = true;

    let centre = |b: i32| i64::from(b * 32 + 16) << 16;
    // Compaction drops `done` at `idx` and `park_band` reuses slot `idx`.
    t.step(&map, &cars, centre(28), centre(28));
    assert!(t.n > idx, "new car spawned into recycled slot {idx}");
    let c = &t.cars[idx];
    assert!(!c.done);
    assert!(!c.resident, "stale resident flag must be cleared");
    assert!(!c.locked, "stale locked flag must be cleared");
    assert!(!c.invuln, "stale invuln flag must be cleared");
    assert_eq!(c.swap, 0);
    assert_eq!(c.cruise, 0);
    let ser = c.serial;

    t.step(&map, &cars, centre(200), centre(200));
    assert!(
        t.find_car(ser).is_none(),
        "recycled traffic car must despawn once out of range"
    );
}

#[test]
fn driving_south_and_east_spawns_traffic_ahead_not_only_north() {
    use ppc_sim::traffic::Traffic;
    use std::collections::HashSet;

    let map = SimMap::new(grid_city(FAR_STATION), WallTiles::gta(1));
    let cars = vec![saloon()];
    let centre = |b: i32| i64::from(b * 32 + 16) << 16;

    // Drive south: cars must spawn on the south (leading) edge.
    let mut t = Traffic::new(&map, 7);
    t.set_view(SimView::GAME);
    t.fleet_cap = Traffic::cap_for(SimView::GAME);
    t.park(&map, &cars, 28, 20, 8, t.fleet_cap);
    let mut seen: HashSet<u64> = t.live().map(|c| c.serial).collect();
    let mut spawned_south = 0usize;
    t.set_player(true, centre(28), centre(20), 4 << 16, 2, 16);
    for k in 1..=200i32 {
        let py = centre(20) + i64::from(k) * (4 << 16);
        let cby = (py >> 21) as i32;
        t.set_player(true, centre(28), py, 4 << 16, 2, 16);
        t.step(&map, &cars, centre(28), py);
        for c in t.live() {
            if seen.insert(c.serial) && c.block().1 > cby {
                spawned_south += 1;
            }
        }
    }
    assert!(
        spawned_south > 0,
        "driving south should spawn traffic ahead (south)"
    );
    assert!(
        t.live().filter(|c| !c.abandoned).count() >= t.fleet_cap / 2,
        "fleet stayed populated driving south"
    );

    // Drive east: cars must spawn on the east (leading) edge.
    let mut t = Traffic::new(&map, 7);
    t.set_view(SimView::GAME);
    t.fleet_cap = Traffic::cap_for(SimView::GAME);
    t.park(&map, &cars, 18, 28, 8, t.fleet_cap);
    let mut seen: HashSet<u64> = t.live().map(|c| c.serial).collect();
    let mut spawned_east = 0usize;
    t.set_player(true, centre(18), centre(28), 4 << 16, 2, 16);
    for k in 1..=176i32 {
        let px = centre(18) + i64::from(k) * (4 << 16);
        let cbx = (px >> 21) as i32;
        t.set_player(true, px, centre(28), 4 << 16, 2, 16);
        t.step(&map, &cars, px, centre(28));
        for c in t.live() {
            if seen.insert(c.serial) && c.block().0 > cbx {
                spawned_east += 1;
            }
        }
    }
    assert!(
        spawned_east > 0,
        "driving east should spawn traffic ahead (east)"
    );
    assert!(
        t.live().filter(|c| !c.abandoned).count() >= t.fleet_cap / 2,
        "fleet stayed populated driving east"
    );
}

#[test]
fn traffic_spawns_ahead_of_him_more_than_behind_whichever_way_he_drives() {
    use ppc_sim::traffic::Traffic;
    use std::collections::HashSet;

    // Each way in turn, from the middle of the grid at 4 px a tick: the
    // cars that turn up past him are counted against those behind him.
    let map = SimMap::new(grid_city(FAR_STATION), WallTiles::gta(1));
    let cars = vec![saloon()];
    for (name, dx, dy) in [
        ("north", 0, -1),
        ("south", 0, 1),
        ("west", -1, 0),
        ("east", 1, 0),
    ] {
        let mut t = Traffic::new(&map, 7);
        t.set_view(SimView::GAME);
        t.fleet_cap = Traffic::cap_for(SimView::GAME);
        let (mut x, mut y) = (centre(32), centre(32));
        t.set_player(true, x, y, 4 << 16, 2, 16);
        let mut seen: HashSet<u64> = HashSet::new();
        let (mut ahead, mut behind) = (0, 0);
        for _ in 0..150 {
            x += i64::from(dx) * (4 << 16);
            y += i64::from(dy) * (4 << 16);
            t.set_player(true, x, y, 4 << 16, 2, 16);
            t.step(&map, &cars, x, y);
            let (pbx, pby) = ((x >> 21) as i32, (y >> 21) as i32);
            for c in t.live() {
                if !seen.insert(c.serial) {
                    continue;
                }
                let along = (c.block().0 - pbx) * dx + (c.block().1 - pby) * dy;
                if along > 0 {
                    ahead += 1;
                } else if along < 0 {
                    behind += 1;
                }
            }
        }
        assert!(
            ahead > behind,
            "driving {name}: {ahead} cars spawned ahead, {behind} behind"
        );
    }
}

#[test]
fn a_car_put_down_at_a_junctions_edge_starts_standing() {
    use ppc_sim::traffic::Traffic;

    // Put down at speed with its nose on the box, a car rolls into a box
    // that is busy before it can stop; there it starts at the line.
    let map = SimMap::new(grid_city(FAR_STATION), WallTiles::gta(1));
    let cars = vec![saloon()];
    let mut t = Traffic::new(&map, 7);
    t.set_view(SimView::GAME);
    let placed = t.park(&map, &cars, 32, 32, 12, 60);
    assert!(placed >= 20, "the grid takes cars: {placed}");
    let (mut at_line, mut away) = (0, 0);
    for c in t.live() {
        let (bx, by) = c.block();
        let (hx, hy) = match c.angle {
            0 => (0, -1),
            64 => (1, 0),
            128 => (0, 1),
            _ => (-1, 0),
        };
        if t.is_junction(bx + hx, by + hy, c.layer) {
            assert_eq!(
                c.speed, 0,
                "car {} at ({bx},{by}) faces a junction",
                c.serial
            );
            at_line += 1;
        } else {
            assert!(c.speed > 0, "car {} at ({bx},{by}) starts moving", c.serial);
            away += 1;
        }
    }
    assert!(
        at_line > 0 && away > 0,
        "both kinds were put down: {at_line} / {away}"
    );
}

#[test]
fn offscreen_stuck_car_inside_keep_zone_retires() {
    use ppc_sim::traffic::Traffic;

    let mut b = CmpBuilder::new(1);
    let floor = Block {
        faces: [0, 0, 0, 0, 1],
        ..Block::default()
    };
    for x in 26..=48u8 {
        b.set(x, 28, 1, floor).set(x, 28, 2, block(PAVEMENT));
    }
    // Isolated 1-block road with no exits at dx = +17: outside in_view
    // (12 + 3 = 15) but inside in_keep_zone (12 + 9 = 21).
    b.set(45, 28, 2, block(ROAD));
    let map = SimMap::new(Cmp::parse(&b.build()).unwrap(), WallTiles::gta(1));
    let cars = vec![saloon()];
    let mut t = Traffic::new(&map, 1);
    t.set_view(SimView::GAME);

    let centre = |blk: i32| i64::from(blk * 32 + 16) << 16;
    let ser = t
        .abandon(&cars, 0, centre(45), centre(28), 64, 2, -1, 0)
        .unwrap();
    assert!(t.wake(ser));
    for _ in 0..700 {
        t.step(&map, &cars, centre(28), centre(28));
    }
    assert!(
        t.find_car(ser).is_none(),
        "off-screen dead-end car inside keep zone must retire"
    );
}

#[test]
fn wreck_stays_alive_in_view_at_high_speed_zoom() {
    use ppc_sim::traffic::Traffic;
    use ppc_sim::view::ZOOM_MAX;

    let map = SimMap::new(grid_city(FAR_STATION), WallTiles::gta(1));
    let cars = vec![saloon()];
    let mut t = Traffic::new(&map, 1);
    let wide = SimView::GAME.at(ZOOM_MAX);
    t.set_view(wide);

    let centre = |b: i32| i64::from(b * 32 + 16) << 16;
    // dx = 22 is inside wide.half_w (25), beyond WRECK_KEEP_BLOCKS (20).
    let ser = t
        .abandon(&cars, 0, centre(50), centre(28), 0, 2, -1, 100)
        .unwrap();
    t.car_mut(ser).unwrap().wrecked = true;
    t.step(&map, &cars, centre(28), centre(28));
    assert!(
        t.find_car(ser).is_some(),
        "wreck inside high-speed zoomed view must not despawn"
    );
}

#[test]
fn fleet_cap_scales_with_sim_view() {
    use ppc_sim::traffic::Traffic;
    use ppc_sim::view::ZOOM_MAX;

    let amigta1 = Traffic::cap_for(SimView::AMIGTA1);
    let rest = Traffic::cap_for(SimView::GAME);
    let zoomed = Traffic::cap_for(SimView::GAME.at(ZOOM_MAX));
    assert_eq!(amigta1, 20);
    assert!(rest > amigta1, "GAME cap {rest} > AMIGTA1 cap {amigta1}");
    assert!(zoomed > rest, "zoomed cap {zoomed} > rest GAME cap {rest}");
}

#[test]
fn peds_spawn_on_non_layer_2_pavement() {
    use ppc_sim::map::ground;

    for target_layer in [1i32, 3i32] {
        let mut b = CmpBuilder::new(1);
        let floor = Block {
            faces: [0, 0, 0, 0, 1],
            ..Block::default()
        };
        for x in 5..45 {
            for y in 5..45 {
                let kind = if (24..26).contains(&x) {
                    ROAD
                } else {
                    PAVEMENT
                };
                if target_layer == 1 {
                    b.set(x, y, 0, floor).set(x, y, 1, block(kind));
                } else {
                    b.set(x, y, 2, floor).set(x, y, 3, block(kind));
                }
            }
        }
        let mut w = world(&b, south(25, 25));
        w.player.layer = target_layer;
        run(&mut w, Buttons::NONE, 120);
        let living: Vec<_> = w
            .peds
            .p
            .iter()
            .filter(|p| p.alive && !p.corpse && !p.mission)
            .collect();
        assert!(
            !living.is_empty(),
            "expected ambient peds on pavement layer {target_layer}"
        );
        for p in living {
            assert_eq!(p.layer, target_layer);
            assert_eq!(
                w.map
                    .nav_ground((p.x >> 21) as i32, (p.y >> 21) as i32, p.layer),
                ground::PAVEMENT
            );
        }
    }
}

#[test]
fn ped_cap_scales_with_sim_view_and_grows_pool_when_zoomed() {
    use ppc_sim::peds::{AMIGTA1_PEDS, GAME_PEDS_MAX, GAME_PEDS_REST, Peds};
    use ppc_sim::view::ZOOM_MAX;

    assert_eq!(Peds::cap_for(SimView::AMIGTA1), AMIGTA1_PEDS);
    assert_eq!(Peds::cap_for(SimView::GAME), GAME_PEDS_REST);
    assert_eq!(Peds::cap_for(SimView::GAME.at(ZOOM_MAX)), GAME_PEDS_MAX);

    let mut b = CmpBuilder::new(1);
    let floor = Block {
        faces: [0, 0, 0, 0, 1],
        ..Block::default()
    };
    for x in 20..30 {
        for y in 5..200 {
            let kind = if (24..26).contains(&x) {
                ROAD
            } else {
                PAVEMENT
            };
            b.set(x, y, 1, floor).set(x, y, 2, block(kind));
        }
    }
    let mut w = world(&b, south(25, 15));
    assert_eq!(w.peds.cap(), GAME_PEDS_REST);
    w.put_in_car(0, 25, 15, 128);
    run(&mut w, Buttons::UP, 180);
    assert!(
        w.view_now().half_w > SimView::GAME.half_w,
        "expected camera speed zoom: {:?}",
        w.view_now()
    );
    assert!(
        w.peds.cap() > GAME_PEDS_REST,
        "expected ped cap {} > rest {GAME_PEDS_REST}",
        w.peds.cap()
    );
    assert!(
        w.peds.p.len() >= w.peds.cap(),
        "pool len {} < cap {}",
        w.peds.p.len(),
        w.peds.cap()
    );
}

#[test]
fn krishna_line_retires_when_far_away_and_resets_counter() {
    use ppc_sim::peds::line;

    let mut w = world(&pavements(), south(20, 25));
    w.peds.clear();
    let at = |b: i64| (b * 32 + 16) << 16;
    let l = w.peds.spawn_line(at(20), at(25), 2, 64).unwrap();
    w.peds.made = 123;
    w.step(TickInput::default());
    assert_eq!(w.peds.leader, Some(l));
    assert_eq!(w.peds.p.iter().filter(|p| p.in_line()).count(), 7);
    w.drain_log();

    // Move player far away (> view_hw + 16 = 28 and > view_hh + 16 = 23).
    w.player.x = at(55) as i32;
    w.player.y = at(55) as i32;
    run(&mut w, Buttons::NONE, 5);

    assert_eq!(w.peds.leader, None, "far Krishna line should retire");
    assert_eq!(w.peds.p.iter().filter(|p| p.in_line()).count(), 0);
    assert_eq!(
        w.peds
            .p
            .iter()
            .filter(|p| p.alive && p.line == line::LEADERLESS)
            .count(),
        0,
        "clean retirement must not trigger leader-death scatter"
    );
    assert!(!log_has(&mut w, "is dead"), "unexpected leader-death log");
    assert!(
        w.peds.made < 20,
        "counter should reset after retiring far line, got {}",
        w.peds.made
    );
}

#[test]
fn offscreen_corpses_are_recycled_by_ambient_spawner_when_pool_is_full() {
    let mut w = world(&pavements(), south(25, 25));
    w.peds.clear();
    let at = |b: i64| (b * 32 + 16) << 16;
    for p in &mut w.peds.p {
        *p = Default::default();
        p.alive = true;
        p.corpse = true;
        p.mission = false;
        p.svc_q = 0;
        p.layer = 2;
        p.x = at(5);
        p.y = at(5);
    }

    run(&mut w, Buttons::NONE, 30);

    let living_ambient = w
        .peds
        .p
        .iter()
        .filter(|p| p.alive && !p.corpse && !p.mission)
        .count();
    assert!(
        living_ambient > 0,
        "ambient spawner should recycle off-screen corpse slots when pool is full"
    );
    assert!(w.peds.stats.spawned > 0);
}

#[test]
fn ped_police_dresses_ped_in_uniform_and_slow_car_squashes_him() {
    use ppc_sim::peds::frame;

    // [102] 1187..1190: PED_ON with remap 33 followed by PED_POLICE.
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        158 (768,640,256) FUTUREPED 0 0\n-1\n\
        1 PED_ON 158 0 0 33 0\n2 PED_POLICE 158 3 0 0 0\n3 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(10, 10));
    w.load_section(section);
    assert!(w.start_mission());
    let mut vm = w.mission.take().unwrap();
    vm.run_frame(&mut w);
    vm.run_frame(&mut w);
    assert_eq!(vm.running()[0].1, 3);
    let ped = w.peds.p.iter().position(|p| p.alive && p.mission).unwrap();
    let p = &w.peds.p[ped];
    assert!(p.uniform);
    assert_eq!(p.remap, 0);
    assert!(!p.cop);
    assert!(p.sprite_frame() >= frame::COP_SET);

    // Slow non-zero car speed (< RUN_OVER_SPEED) squashes a PED_POLICE ped
    // without incrementing cop-kill stats.
    let (px, py, layer) = (p.x, p.y, p.layer);
    let hits = w.peds.ram(px, py, 0, 8, 5, layer, 1);
    assert_eq!(hits.len(), 1);
    assert!(w.peds.p[ped].corpse);
    assert_eq!(w.peds.stats.cops_killed, 0);
}

#[test]
fn ped_police_on_seated_driver_survives_checkpoint_and_dresses_on_exit() {
    // [103] 4810..4862: CAR_ON -> GET_DRIVER_INFO -> PED_POLICE -> PED_OUT_OF_CAR.
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        1272 (12,10,4) FUTURECAR 0 0\n1274 (0,0,0) DUMMY 0 0\n-1\n\
        1 CAR_ON 1272 0 0 0 0\n2 GET_DRIVER_INFO 1272 0 2 1274 0\n\
        3 PED_POLICE 1274 0 0 0 0\n4 PED_OUT_OF_CAR 1272 5 6 0 0\n\
        5 DONOWT 0 0 0 0 0\n6 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let fresh = || world(&b, south(10, 10));
    let mut w = fresh();
    w.load_section(section);
    assert!(w.start_mission());
    let mut vm = w.mission.take().unwrap();
    for _ in 0..3 {
        vm.run_frame(&mut w);
    }
    assert_eq!(vm.running()[0].1, 4);
    assert!(w.peds.p.iter().all(|p| !p.alive));
    w.mission = Some(vm);

    let mut restored = fresh();
    restored
        .restore_checkpoint(&w.checkpoint().unwrap())
        .unwrap();
    assert_eq!(w.hash(), restored.hash());

    for w in [&mut w, &mut restored] {
        let mut vm = w.mission.take().unwrap();
        vm.run_frame(w);
        assert_eq!(vm.running()[0].1, 5);
        let p = w.peds.p.iter().find(|p| p.alive && p.mission).unwrap();
        assert!(p.uniform);
        assert_eq!(p.remap, 0);
        assert!(!p.cop);
        w.mission = Some(vm);
    }
    assert_eq!(w.hash(), restored.hash());
}

#[test]
fn object_declaration_survives_reset_and_checkpoint_and_honors_kill_obj() {
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
        200 (4576,12448,256) OBJECT 47 0\n\
        201 (4512,12448,256) OBJECT 47 256\n-1\n\
        1 RESET 0 2 0 0 0\n\
        2 SURVIVE 0 3 0 1 0\n\
        3 KILL_OBJ 200 4 0 0 100\n\
        4 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let b = CmpBuilder::new(1);
    let fresh = || world(&b, south(12, 10));
    let mut w = fresh();
    w.load_section(section);
    assert!(w.start_mission());
    let mut vm = w.mission.take().unwrap();
    assert_eq!(vm.objects.len(), 2);
    assert_eq!(vm.objects[0].at, [4576, 12448, 256]);
    assert_eq!(vm.objects[0].object, 47);
    assert!(!vm.objects[0].gone);

    // RESET keeps unflagged OBJECT declarations.
    vm.run_frame(&mut w);
    assert_eq!(vm.running()[0].1, 2);
    assert_eq!(vm.objects.len(), 2);
    assert!(!vm.objects[0].gone);
    assert!(!vm.objects[1].gone);
    w.mission = Some(vm);

    let mut restored = fresh();
    restored
        .restore_checkpoint(&w.checkpoint().unwrap())
        .unwrap();
    assert_eq!(w.hash(), restored.hash());
    assert_eq!(
        restored.mission.as_ref().unwrap().objects,
        w.mission.as_ref().unwrap().objects
    );

    // KILL_OBJ marks the object gone and survives checkpointing.
    let mut vm = w.mission.take().unwrap();
    for _ in 0..3 {
        vm.run_frame(&mut w);
    }
    assert_eq!(vm.running()[0].1, 4);
    assert!(vm.objects[0].gone);
    assert!(!vm.objects[1].gone);
    assert_eq!(w.score.score, 100);
    w.mission = Some(vm);

    let mut restored_after = fresh();
    restored_after
        .restore_checkpoint(&w.checkpoint().unwrap())
        .unwrap();
    assert_eq!(w.hash(), restored_after.hash());
    assert!(restored_after.mission.as_ref().unwrap().objects[0].gone);
    assert!(!restored_after.mission.as_ref().unwrap().objects[1].gone);
}

#[test]
fn a_chasing_cop_follows_him_round_a_corner_without_stopping() {
    // He drives east along y = 13 and turns south at the junction; the cop is
    // three blocks behind. Its cut-off lane used to steer it onto the pavement
    // beside the street, where it had no road and stood for four seconds.
    for turn_col in [36, 37] {
        let (map, cars, mut t) = chase_fleet(31, 13, 64);
        t.set_wanted(1, true);
        let (mut x, mut y) = (centre(34), centre(13));
        let v = 3i64 << 16;
        let (mut turned, mut still, mut worst) = (false, 0, 0);
        for _ in 0..500 {
            if turned {
                y += v;
            } else {
                x += v;
                if x >= centre(turn_col) {
                    turned = true;
                    x = centre(turn_col);
                }
            }
            t.set_player(true, x, y, v, 2, 16);
            t.step(&map, &cars, x, y);
            still = if the_cop(&t).speed == 0 { still + 1 } else { 0 };
            worst = worst.max(still);
        }
        let c = the_cop(&t);
        assert!(
            worst < 20,
            "column {turn_col}: it stood still for {worst} ticks"
        );
        assert!(
            (c.x >> 16) / 32 >= i64::from(turn_col) - 1
                && (c.x >> 16) / 32 <= i64::from(turn_col) + 1,
            "column {turn_col}: it followed him into the street, at block {}",
            (c.x >> 16) / 32
        );
        assert!(
            (c.y >> 16) / 32 > 40,
            "column {turn_col}: it came down the street, at y {}",
            (c.y >> 16) / 32
        );
    }
}

/// A cop three blocks behind a car rolling east at `vpx` px a tick; the player's box goes
/// through `Traffic::ram` every tick as the world does. Returns, per tick, the cop's gap behind
/// him (px), its speed and whether it is knocked loose.
fn ram_chase(vpx: i64, ticks: usize) -> Vec<(i64, i64, i32)> {
    ram_chase_at(vpx << 16, 1, ticks)
}

/// [`ram_chase`] with his speed in 16.16 and the wanted level.
fn ram_chase_at(v: i64, level: i32, ticks: usize) -> Vec<(i64, i64, i32)> {
    let (map, cars, mut t) = chase_fleet(26, 13, 64);
    t.set_wanted(level, true);
    let (mut x, y) = (centre(30), centre(13));
    let (hl, hw) = (i32::from(cars[0].length) / 2, i32::from(cars[0].width) / 2);
    let mut out = Vec::new();
    for _ in 0..ticks {
        x += v;
        t.set_player(true, x, y, v, 2, 16);
        t.step(&map, &cars, x, y);
        let r = t.ram(&cars, x, y, 64, hl, hw, v, 0, i64::from(cars[0].mass), 2);
        x += r.dpx;
        let c = the_cop(&t);
        out.push(((x - c.x) >> 16, c.speed, c.knock));
    }
    out
}

#[test]
fn a_chasing_cop_keeps_shoving_the_car_it_has_caught() {
    // The original, on a long road: a chaser that reaches the car's bumper loses its speed to
    // his, then keeps its foot down and pushes him along, close behind, for as long as the road
    // lasts. It is never knocked loose, and never falls back for another run at him.
    let run = ram_chase(2, 480);
    let touch = run
        .iter()
        .position(|&(gap, _, _)| gap < 60)
        .expect("it catches him");
    assert!(
        run[touch..].iter().all(|&(_, _, knock)| knock == 0),
        "never knocked loose"
    );
    let pressed = &run[touch + 40..];
    assert!(!pressed.is_empty());
    assert!(
        pressed.iter().all(|&(gap, speed, _)| gap < 70 && speed > 0),
        "it stays on his bumper, driving: {:?}",
        pressed.iter().map(|r| (r.0, r.1)).max_by_key(|r| r.0)
    );
}

#[test]
fn a_chaser_catches_a_man_driving_at_four_blocks_a_second_at_any_level() {
    // The original's hunter ran at 13.5 blocks/s. Ours topped out at 5, and a
    // man driving at 3 px a tick (4.4 blocks/s) was out of reach at one head.
    for level in 1..=4 {
        let run = ram_chase_at(3 << 16, level, 300);
        assert!(run[0].0 > 100, "it starts well behind him");
        assert!(run.iter().any(|r| r.0 < 60), "level {level}: on his bumper");
    }
}

#[test]
fn the_first_bump_on_a_man_driving_on_knocks_the_cop_askew_once() {
    // GTA8, the recorded chase: the cop hit him from behind, slewed, dropped
    // back a car's length or two and came on again.
    let run = ram_chase_at(9 << 14, 4, 420);
    let hit = run.iter().position(|r| r.2 > 0).expect("a bump");
    let back = run[hit..hit + 60].iter().map(|r| r.0).max().unwrap();
    assert!(back > run[hit].0 + 16, "it drops back: {back} px");
    // Being askew lasts 24 ticks at most. A longer slide is another police
    // car running into the back of this one. It may be knocked again only
    // after 250 ticks.
    let askew = run[..hit + 250]
        .windows(2)
        .filter(|w| w[0].2 == 0 && (1..=24).contains(&w[1].2))
        .count();
    assert_eq!(askew, 1, "once, not at every touch");
    assert!(
        run[hit + 60..].iter().any(|r| r.0 < 70),
        "it catches him again"
    );
}

#[test]
fn a_checkpoint_in_the_middle_of_a_skid_replays_the_same() {
    let fresh = || {
        let mut w = city_world(FAR_STATION, south(34, 13));
        w.put_in_car(0, 34, 13, 64);
        w.traffic.clear();
        w.traffic.fleet_cap = 0;
        w.drop_copcar(-4, 0, 64);
        w.score.force_level(1);
        w
    };
    let mut w = fresh();
    for _ in 0..60 {
        w.step(TickInput::default());
        if w.traffic.cars[..w.traffic.n].iter().any(|c| c.knock > 0) {
            break;
        }
    }
    run(&mut w, Buttons::NONE, 5);
    assert!(
        w.traffic.cars[..w.traffic.n].iter().any(|c| c.knock > 0),
        "mid skid"
    );
    let saved = w.checkpoint().unwrap();
    let mut again = fresh();
    again.restore_checkpoint(&saved).unwrap();
    for k in 0..200 {
        assert_eq!(w.hash(), again.hash(), "tick {k}");
        w.step(TickInput::default());
        again.step(TickInput::default());
    }
}

#[test]
fn remap_car_repaints_the_parked_car_and_it_keeps_the_paint_across_a_checkpoint() {
    // MISSUK.INI's `3292 PARKED_ON 1008`, then `3305 REMAP_CAR 1008 0 0 3 0`.
    // In gta8_uk.exe the car took paint 3, as CHECK_CAR reads it
    // (docs/M6B_PROBES.md, REMAP_CAR).
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         1 (20,15,4) FUTURECAR 0 512\n2 1 (15,15,4) PLAYER 1 256\n-1\n\
         10 PARKED_ON 1 0 0 0 0\n11 REMAP_CAR 1 0 0 3 10\n12 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let fresh = || {
        let mut w = world(&b, south(15, 15));
        w.load_section(section);
        assert!(w.start_mission());
        w.drain_log();
        w
    };
    let mut w = fresh();
    let mut ticks = 0;
    loop {
        let log: Vec<String> = w.drain_log().into_iter().map(|l| l.text).collect();
        if log.iter().any(|l| l.contains("mission: car 1 repainted 3")) {
            let world = |l: &String| l.starts_with("car: ") && l.ends_with(" repainted 3");
            assert!(log.iter().any(world), "{log:?}");
            break;
        }
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(ticks < 200, "REMAP_CAR never ran");
    }
    assert_eq!(w.score.score, 10, "p5");
    let paints = |w: &World| w.traffic.standing().map(|c| c.remap).collect::<Vec<_>>();
    assert_eq!(paints(&w), [2], "the fleet keeps paint 3 as remap 2");
    let saved = w.checkpoint().unwrap();
    let mut w = fresh();
    w.restore_checkpoint(&saved).unwrap();
    assert_eq!(paints(&w), [2]);
}

#[test]
fn expl_last_blows_up_his_starting_car_before_he_has_driven_any() {
    // London's `733 EXPL_LAST 0 0 0 0 0`. In GTA8.EXE, with the player never
    // in a car, it blew up the car his PLAYER declaration names, not another
    // parked one (docs/M6B_PROBES.md, EXPL_LAST).
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         1 1 (20,15,4) PARKED 0 512\n3 1 (20,20,4) PARKED 0 512\n\
         2 1 (15,15,4) PLAYER 1 256\n-1\n\
         10 SURVIVE 0 0 0 5 0\n11 EXPL_LAST 0 0 0 0 10\n12 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.load_section(section);
    assert!(w.start_mission());
    w.drain_log();
    let mut ticks = 0;
    loop {
        let log: Vec<String> = w.drain_log().into_iter().map(|l| l.text).collect();
        if log.iter().any(|l| l.contains("mission: his last car")) {
            assert!(log.iter().any(|l| l.contains("blew up")), "{log:?}");
            break;
        }
        run(&mut w, Buttons::NONE, 1);
        ticks += 1;
        assert!(ticks < 200, "EXPL_LAST never ran");
    }
    assert_eq!(w.score.score, 10, "p5 only: the blast pays nothing");
    let wrecks: Vec<i64> = w
        .traffic
        .standing()
        .filter(|c| c.wrecked)
        .map(|c| c.y >> 16)
        .collect();
    assert_eq!(wrecks.len(), 1, "only his car");
    assert!(
        wrecks[0] < 18 * 64,
        "the car at (20,15), not (20,20): {wrecks:?}"
    );
}

#[test]
fn a_cop_ahead_of_a_man_driving_on_stops_across_his_way() {
    // Owner, in the original: a police car that arrives in front of him does not ram, it stops
    // where he must swerve to miss it. He drives east at 3 px a tick along y = 13 towards a cop
    // placed at block 34, already within reach; it stands still before he reaches it, and nobody gets out.
    let (map, cars, mut t) = chase_fleet(34, 13, 64);
    t.set_wanted(1, true);
    let (mut x, y) = (centre(27), centre(13));
    let v = 3i64 << 16;
    let mut stopped_at = None;
    for _ in 0..600 {
        x += v;
        t.set_player(true, x, y, v, 2, 16);
        t.step(&map, &cars, x, y);
        assert!(
            t.take_cop_out().is_none(),
            "nobody gets out to a moving car"
        );
        let c = the_cop(&t);
        if c.x > x && stopped_at.is_none() && c.speed == 0 {
            stopped_at = Some((c.x - x) >> 16);
        }
        if c.x <= x {
            break;
        }
    }
    let gap = stopped_at.expect("it stops before he reaches it");
    assert!(gap > 32, "it stopped with room to swerve, {gap} px ahead");
}

#[test]
fn a_cop_on_foot_shoots_at_a_guilty_man_driving_away() {
    // Owner, in the original: the cop walks to his stopped car, and fires at it once it drives
    // off, whatever the heat.
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..40, 5..40);
    let mut w = world(&b, south(15, 15));
    w.peds.clear();
    w.put_in_car(0, 15, 15, 0);
    w.score.force_level(1);
    w.score.crime(ppc_sim::score::crime::SHUNT);
    assert!(w.score.guilty);
    let (px, py, pl) = (i64::from(w.player.x), i64::from(w.player.y), w.player.layer);
    assert!(w.peds.spawn_cop(px, py + (3 << 21), pl, 0));
    let ci = w.peds.last.unwrap();
    w.peds.p[ci].arrest_wait = 0;
    w.peds.p[ci].exit_wait = 0;
    let fired = w.weapons.stats.fired;
    let start = w.peds.p[ci].y;
    run(&mut w, Buttons::UP, 150);
    assert!(w.weapons.stats.fired > fired, "the cop fired at his car");
    assert!(
        start - w.peds.p[ci].y > 32 << 16,
        "and ran after it as he did"
    );
}

#[test]
fn remap_car_paint_0_restores_its_colours_and_13_or_minus_1_change_nothing() {
    // Measured in gta8_uk.exe (docs/M6B_PROBES.md, REMAP_CAR): paint 0 after
    // 3 brought back the car's own colours, and 13 and -1 left it as it was;
    // each paid p5 and took p2, as did a car not yet made.
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         1 (20,15,4) FUTURECAR 0 512\n6 (20,20,4) FUTURECAR 0 512\n\
         2 1 (15,15,4) PLAYER 1 256\n-1\n\
         10 PARKED_ON 1 0 0 0 0\n11 REMAP_CAR 1 0 0 3 1\n\
         12 REMAP_CAR 1 0 0 13 2\n13 REMAP_CAR 1 0 0 -1 4\n\
         14 REMAP_CAR 6 0 0 2 8\n15 REMAP_CAR 1 0 0 0 16\n16 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 15));
    w.load_section(section);
    assert!(w.start_mission());
    let paints = |w: &World| w.traffic.standing().map(|c| c.remap).collect::<Vec<_>>();
    let mut seen = Vec::new();
    for _ in 0..200 {
        run(&mut w, Buttons::NONE, 1);
        if seen.last() != Some(&(w.score.score, paints(&w))) {
            seen.push((w.score.score, paints(&w)));
        }
        if w.score.score == 31 {
            break;
        }
    }
    assert_eq!(
        seen.iter()
            .skip_while(|(s, _)| *s == 0)
            .cloned()
            .collect::<Vec<_>>(),
        [
            (1, vec![2]),
            (3, vec![2]),
            (7, vec![2]),
            (15, vec![2]),
            (31, vec![-1])
        ],
        "{seen:?}"
    );
}

#[test]
fn parked_and_futurecar_turns_run_anticlockwise_from_south() {
    // GTA8.EXE: 0 south (128), 128 SE (96), 256 east (64), 512 north (0), 768 west (192).
    let text = "[1]\nT, 22, nyc.cmp, 0,\n1 1\n\
         10 1 (10,15,4) PARKED 0 0\n11 1 (12,15,4) PARKED 0 128\n\
         12 1 (14,15,4) PARKED 0 256\n13 1 (16,15,4) PARKED 0 512\n\
         14 1 (18,15,4) PARKED 0 768\n\
         20 (10,18,4) FUTURECAR 0 0\n21 (12,18,4) FUTURECAR 0 128\n\
         22 (14,18,4) FUTURECAR 0 256\n23 (16,18,4) FUTURECAR 0 512\n\
         24 (18,18,4) FUTURECAR 0 768\n\
         2 1 (15,12,4) PLAYER 1 256\n-1\n\
         30 PARKED_ON 20 0 0 0 0\n31 PARKED_ON 21 0 0 0 0\n\
         32 PARKED_ON 22 0 0 0 0\n33 PARKED_ON 23 0 0 0 0\n\
         34 PARKED_ON 24 0 0 0 0\n35 DONOWT 0 0 0 0 0\n-1\n";
    let section = &ppc_formats::mission::parse(text.as_bytes()).unwrap()[0];
    let mut b = CmpBuilder::new(1);
    street(&mut b, 5..25, 5..25);
    let mut w = world(&b, south(15, 12));
    w.load_section(section);
    assert!(w.start_mission());
    run(&mut w, Buttons::NONE, 10);
    let parked_faces: Vec<i32> = [10, 12, 14, 16, 18]
        .into_iter()
        .map(|bx| {
            w.traffic
                .standing()
                .find(|c| c.block() == (bx, 15))
                .expect("parked car")
                .face
        })
        .collect();
    assert_eq!(parked_faces, [128, 96, 64, 0, 192], "PARKED");
    let futurecar_faces: Vec<i32> = [10, 12, 14, 16, 18]
        .into_iter()
        .map(|bx| {
            w.traffic
                .standing()
                .find(|c| c.block() == (bx, 18))
                .expect("futurecar")
                .face
        })
        .collect();
    assert_eq!(futurecar_faces, [128, 96, 64, 0, 192], "FUTURECAR");
}
