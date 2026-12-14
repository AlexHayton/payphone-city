use super::*;
use crate::map::WallTiles;
use ppc_formats::cmp::{Block, Cmp, CmpBuilder};

const ROAD: u16 = 0x20;
const PLAZA: u16 = 0x30;
const WATER: u16 = 0x10;
const WALL: u16 = 0x50;

fn scene(tile: impl Fn(u8, u8) -> u16) -> SimMap {
    let mut b = CmpBuilder::new(1);
    for x in 2..90 {
        for y in 4..24 {
            b.set(
                x,
                y,
                1,
                Block {
                    faces: [0, 0, 0, 0, 1],
                    ..Default::default()
                },
            );
            b.set(
                x,
                y,
                2,
                Block {
                    type_map: tile(x, y),
                    ..Default::default()
                },
            );
        }
    }
    SimMap::new(Cmp::parse(&b.build()).unwrap(), WallTiles::gta(1))
}

fn body(map: &SimMap) -> Body<'_> {
    Body { map, hl: 15, hw: 7 }
}

#[test]
fn a_ramp_connects_levels_but_an_overpass_does_not() {
    let mut b = CmpBuilder::new(1);
    for x in 4..36 {
        for y in 13..18 {
            b.set(
                x,
                y,
                1,
                Block {
                    faces: [0, 0, 0, 0, 1],
                    ..Default::default()
                },
            );
            let slope = if y == 15 && (11..19).contains(&x) {
                (33 + u16::from(x - 11)) << 8
            } else {
                0
            };
            b.set(
                x,
                y,
                2,
                Block {
                    type_map: ROAD | 8 | slope,
                    ..Default::default()
                },
            );
            if x >= 19 {
                b.set(
                    x,
                    y,
                    3,
                    Block {
                        type_map: ROAD | 8,
                        ..Default::default()
                    },
                );
            }
        }
    }
    let map = SimMap::new(Cmp::parse(&b.build()).unwrap(), WallTiles::gta(1));
    let mut t = Traffic::new(&map, 1);
    t.set_player(true, centre(30), centre(15), 0, 3, 0);
    let (path, _) = t
        .terrain_path(body(&map), (8, 15, 2), 64, (30, 15, 3), None)
        .unwrap();
    assert!(path.contains(&(19, 15, 3)));
    assert_ne!(body(&map).step((18, 14, 2), 64), Some((19, 14, 3)));
}

#[test]
fn a_detour_can_exceed_the_lane_route_limit() {
    let map = scene(|x, y| if x == 40 && y != 12 { WALL } else { ROAD | 15 });
    let mut t = Traffic::new(&map, 1);
    t.set_player(true, centre(72), centre(15), 0, 2, 0);
    let (path, _) = t
        .terrain_path(body(&map), (10, 15, 2), 64, (72, 15, 2), None)
        .unwrap();
    assert!(path.len() > route::MAX && path.contains(&(40, 12, 2)));
    assert!(!body(&map).clear(point((39, 15, 2)), point((41, 15, 2)), 64));
}

#[test]
fn narrow_gaps_water_corners_and_unsupported_edges_block_a_car() {
    let map = scene(|x, y| match (x, y) {
        (16, _) => WATER,
        (20, 10) => PLAZA,
        (20, _) | (10, 11) | (11, 10) => WALL,
        _ => PLAZA,
    });
    let small = body(&map);
    let wide = Body { hw: 19, ..small };
    assert!(small.step((19, 10, 2), 64).is_some());
    assert!(wide.step((19, 10, 2), 64).is_none());
    assert!(small.step((15, 10, 2), 64).is_none());
    assert!(small.step((2, 10, 2), 192).is_none());
    assert!(!small.clear(point((10, 10, 2)), point((11, 11, 2)), 96));
}

#[test]
fn an_oncoming_vehicle_changes_the_wrong_way_approach() {
    let map = scene(|_, _| ROAD | 4);
    let mut t = Traffic::new(&map, 1);
    t.set_player(true, centre(26), centre(15), 0, 2, 0);
    let route = |t: &Traffic| {
        t.terrain_path(body(&map), (10, 15, 2), 64, (26, 15, 2), None)
            .unwrap()
            .0
    };
    assert!(route(&t).contains(&(17, 15, 2)));
    t.n = 1;
    t.cars[0] = Car {
        x: centre(17),
        y: centre(15),
        layer: 2,
        face: 192,
        ..Default::default()
    };
    assert!(!route(&t).contains(&(17, 15, 2)));
}

#[test]
fn a_courtyard_needs_an_open_pedestrian_gate() {
    let mut map = scene(|_, _| PLAZA);
    let (from, to) = ((centre(12), centre(14)), (centre(16), centre(14)));
    for y in 4..24 {
        map.set_door_wall(14, y, 2, false, true);
    }
    assert!(walk::waypoint(&map, 2, from, to).is_none());
    map.set_door_wall(14, 16, 2, false, false);
    let mut p = from;
    for _ in 0..12 {
        let q = walk::waypoint(&map, 2, p, to).unwrap();
        assert_ne!(p, q);
        assert!(!map.wall_cross(2, p.0 as i32, p.1 as i32, q.0 as i32, q.1 as i32));
        p = q;
        if p == to {
            return;
        }
    }
    panic!("the officer failed to use the open gate");
}
