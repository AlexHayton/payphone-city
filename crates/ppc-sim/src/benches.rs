//! Park benches placed by the map, which vehicles knock about.
//!
//! Map startup objects with `remap < 128` and `kind == OBJ_BENCH` (`8`, a
//! `32×16×8` object of 13 frames, SANB 40 and MIAMI 72) are owned by
//! [`Benches`] instead of the static sprite batch.
//!
//! Measured in `GTA8.EXE` under DOSBox-X (`bench_drive.probe`,
//! `bench_walk.probe`, docs/M6B_PROBES.md): a bench does not stop a car but
//! costs it speed. The bench rolls over, goes under the car spinning nearly
//! a whole turn, and comes out behind it, upright and up to a block further
//! on; hit again, it does the same. The car never breaks it: the broken
//! frames (`7..=12`) did not show. A walker passes through it and it stays
//! where it is. Here it turns half as far as the original's (owner's call).

use crate::cars;
use crate::hash::{SimHash, StateHasher};
use crate::map::{SimMap, ground};
use ppc_fixed::trig::{cos, sin};
use ppc_formats::cmp::StartupObject;

/// Style object index for a park bench (`STYLE001`–`003` object `0x08`).
pub const OBJ_BENCH: u8 = 8;

/// Bench half-thickness in sim pixels (`32×16` original px = `16×8` sim px).
pub const BENCH_MARGIN: i32 = 4;
/// Offset along the bench's long axis for the end test points (sim px).
const SPAN_HALF: i64 = 6;

/// The roll straight after a hit: frames `1..=6`, a tick each.
const ROLL_TICKS: i32 = 6;
/// How long a knocked bench spins, and the heading steps (of 256) it turns
/// every two ticks: 122 steps in all, about 170°. The original's turned about
/// 340° in the same time; the owner found that too far and had it halved.
pub const BENCH_SPIN_TICKS: i32 = 35;
const SPIN: i32 = 7;
/// Fastest kick per tick in 16.16 sim pixels: with the damping, a slide of
/// 24 px (the original's went 21 and 31).
const MAX_KNOCK_SPEED: i64 = 3 << 16;
/// Snap tiny sliding velocities to zero below this threshold.
const REST_VEL: i64 = 4096;

/// Whether a map startup object is a park bench owned by the simulation.
pub fn is_bench(o: &StartupObject) -> bool {
    o.remap < 128 && o.kind == OBJ_BENCH
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Bench {
    /// Position in 16.16 sim pixels.
    pub x: i64,
    pub y: i64,
    pub layer: i32,
    /// The map's turn in 0..256 steps, clockwise: at 0 its long axis runs
    /// east-west with the back to the north.
    pub angle: i32,
    /// Sliding velocity in 16.16 sim pixels per tick.
    pub vx: i64,
    pub vy: i64,
    /// Heading steps turned every two ticks while spinning.
    pub spin: i32,
    /// Remaining spin ticks.
    pub anim: i32,
}

/// What a vehicle ran into this tick ([`Benches::hit_vehicle`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BenchHit {
    /// Resting benches it knocked away.
    pub knocked: u32,
    /// Benches already knocked that it is still on top of.
    pub dragged: u32,
}

impl BenchHit {
    /// A vehicle's speed (or one part of its velocity) after the hit: each
    /// bench knocked costs a third, each one under it a 32nd a tick. Fitted
    /// to the Bulldog at full throttle through the probe's three benches:
    /// within half a block of `GTA8.EXE` all the way. No other
    /// vehicle was measured.
    pub fn slow(self, v: i64) -> i64 {
        let v = (0..self.knocked).fold(v, |v, _| v - v / 3);
        (0..self.dragged).fold(v, |v, _| v - v / 32)
    }
}

impl Bench {
    /// Sprite frame within [`OBJ_BENCH`]: `0` upright, `1..=6` rolling over.
    pub fn frame(self) -> usize {
        let elapsed = BENCH_SPIN_TICKS - self.anim;
        if self.anim > 0 && elapsed < ROLL_TICKS {
            1 + elapsed.max(0) as usize
        } else {
            0
        }
    }

    /// Whether it is spinning or sliding (a car cannot knock it again yet).
    pub fn moving(self) -> bool {
        self.anim > 0 || self.vx != 0 || self.vy != 0
    }
}

impl SimHash for Bench {
    fn sim_hash(&self, h: &mut StateHasher) {
        h.bytes(&self.x.to_le_bytes());
        h.bytes(&self.y.to_le_bytes());
        h.i32(self.layer);
        h.i32(self.angle);
        h.bytes(&self.vx.to_le_bytes());
        h.bytes(&self.vy.to_le_bytes());
        h.i32(self.spin);
        h.i32(self.anim);
    }
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Benches {
    pub b: Vec<Bench>,
    /// Knocks by vehicles, counting repeats.
    pub stat_knocked: u64,
}

impl Benches {
    pub fn new() -> Self {
        Self::default()
    }

    /// Extract all benches from the map's startup objects.
    pub fn from_map(map: &SimMap) -> Self {
        let b = map
            .cmp()
            .objects
            .iter()
            .filter(|o| is_bench(o))
            .map(|o| {
                let height = 6 * 64 - 1 - i32::from(o.z);
                Bench {
                    x: i64::from(o.x) << 15,
                    y: i64::from(o.y) << 15,
                    layer: (height >> 6).clamp(0, 5),
                    angle: crate::cars::angle_from_1024(i32::from(o.rotation)),
                    ..Bench::default()
                }
            })
            .collect();
        Self { b, stat_knocked: 0 }
    }

    /// Advance sliding and spinning benches by one 50 Hz tick.
    pub fn tick(&mut self, map: &SimMap) {
        for bench in &mut self.b {
            if bench.anim > 0 {
                let elapsed = BENCH_SPIN_TICKS - bench.anim;
                let turned = |ticks: i32| bench.spin * ticks / 2;
                let step = turned(elapsed + 1) - turned(elapsed);
                bench.angle = (bench.angle + step) & 255;
                bench.anim -= 1;
                if bench.anim == 0 {
                    bench.spin = 0;
                }
            }
            if bench.vx == 0 && bench.vy == 0 {
                continue;
            }
            let nx = bench.x + bench.vx;
            let ny = bench.y + bench.vy;
            let (bx, by) = ((nx >> 21) as i32, (ny >> 21) as i32);
            let blocked = !ground::walkable(map.nav_ground(bx, by, bench.layer))
                || map.wall_cross(
                    bench.layer,
                    bench.x as i32,
                    bench.y as i32,
                    nx as i32,
                    ny as i32,
                )
                || map.trunk_hit_box(bench.layer, nx as i32, ny as i32, BENCH_MARGIN);
            if blocked {
                bench.vx = 0;
                bench.vy = 0;
            } else {
                bench.x = nx;
                bench.y = ny;
            }
            bench.vx = (bench.vx * 7) / 8;
            bench.vy = (bench.vy * 7) / 8;
            if bench.vx.abs() < REST_VEL {
                bench.vx = 0;
            }
            if bench.vy.abs() < REST_VEL {
                bench.vy = 0;
            }
        }
    }

    /// Test a moving vehicle's oriented bounding box against benches on
    /// `layer`, knocking every resting bench it touches. `v_vx`, `v_vy`: its
    /// velocity in 16.16 sim px a tick.
    #[allow(clippy::too_many_arguments)]
    pub fn hit_vehicle(
        &mut self,
        cx: i64,
        cy: i64,
        face: i32,
        hl: i32,
        hw: i32,
        layer: i32,
        v_vx: i64,
        v_vy: i64,
    ) -> BenchHit {
        let reach = i64::from(hl.max(hw) + BENCH_MARGIN + SPAN_HALF as i32 + 4) << 16;
        let mut contact = BenchHit::default();
        for bench in &mut self.b {
            if bench.layer != layer {
                continue;
            }
            if (bench.x - cx).abs() > reach || (bench.y - cy).abs() > reach {
                continue;
            }
            // Test centre and both ends along the bench's long axis.
            let (rx, ry) = (i64::from(cos(bench.angle)), i64::from(sin(bench.angle)));
            let hit = [-SPAN_HALF, 0, SPAN_HALF].into_iter().any(|off| {
                let px = bench.x + (rx * off * 4);
                let py = bench.y + (ry * off * 4);
                cars::body_hit(cx, cy, face, hl, hw, px, py, BENCH_MARGIN)
            });
            if !hit {
                continue;
            }
            if bench.moving() {
                contact.dragged += 1;
                continue;
            }
            let (dx, dy) = (bench.x - cx, bench.y - cy);
            let mut kvx = (v_vx + (dx >> 5)).clamp(-MAX_KNOCK_SPEED, MAX_KNOCK_SPEED);
            let mut kvy = (v_vy + (dy >> 5)).clamp(-MAX_KNOCK_SPEED, MAX_KNOCK_SPEED);
            if kvx == 0 && kvy == 0 {
                kvx = i64::from(sin(face)) << 1;
                kvy = -i64::from(cos(face)) << 1;
            }
            // Struck right of the car's centre line it turns clockwise, else
            // anticlockwise, as the original's did hit dead centre.
            let right = (dx * i64::from(cos(face)) + dy * i64::from(sin(face))) >> 30;
            bench.spin = if right > 0 { SPIN } else { -SPIN };
            bench.vx = kvx;
            bench.vy = kvy;
            bench.anim = BENCH_SPIN_TICKS;
            self.stat_knocked += 1;
            contact.knocked += 1;
        }
        contact
    }
}

impl SimHash for Benches {
    fn sim_hash(&self, h: &mut StateHasher) {
        h.u32(self.b.len() as u32);
        for bench in &self.b {
            bench.sim_hash(h);
        }
        h.bytes(&self.stat_knocked.to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::WallTiles;
    use ppc_fixed::fx::block_centre;
    use ppc_formats::cmp::{Block, Cmp, CmpBuilder};

    fn flat_road_map(benches: &[(i16, i16, i16)]) -> SimMap {
        let mut b = CmpBuilder::new(1);
        for by in 8..16 {
            for bx in 8..16 {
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
                        type_map: (u16::from(ground::ROAD) << 4) | 0x0F,
                        ..Default::default()
                    },
                );
            }
        }
        for &(ox, oy, rotation) in benches {
            b.object(StartupObject {
                x: ox,
                y: oy,
                z: 255,
                kind: OBJ_BENCH,
                remap: 0,
                rotation,
                pitch: 0,
                roll: 0,
            });
        }
        // A parked car whose model happens to be 8 (remap >= 128) is not a bench.
        b.object(StartupObject {
            x: 10 * 64,
            y: 10 * 64,
            z: 255,
            kind: OBJ_BENCH,
            remap: 128,
            rotation: 0,
            pitch: 0,
            roll: 0,
        });
        SimMap::new(Cmp::parse(&b.build()).unwrap(), WallTiles::NONE)
    }

    #[test]
    fn a_car_knocks_a_bench_on_and_it_spins_to_rest_upright() {
        let (cx, cy) = (i64::from(block_centre(11)), i64::from(block_centre(11)));
        let map = flat_road_map(&[((cx >> 15) as i16, (cy >> 15) as i16, 0)]);
        let mut benches = Benches::from_map(&map);
        assert_eq!(benches.b.len(), 1);
        assert_eq!(benches.b[0].layer, 2);
        assert_eq!(benches.b[0].frame(), 0);

        // A car heading south at 3 px a tick, its nose on the bench.
        let v = 3 << 16;
        let car_y = cy - (10 << 16);
        let hit = benches.hit_vehicle(cx, car_y, 128, 12, 6, 2, 0, v);
        assert_eq!((hit.knocked, hit.dragged), (1, 0));
        assert_eq!(hit.slow(v), 2 << 16, "a third of its speed");
        assert_eq!(benches.b[0].frame(), 1);
        assert_eq!(benches.b[0].vy, v, "off at the car's speed");
        // Until it rests it only drags on the car.
        let hit = benches.hit_vehicle(cx, car_y, 128, 12, 6, 2, 0, v);
        assert_eq!((hit.knocked, hit.dragged), (0, 1));
        assert!((v * 9 / 10..v).contains(&hit.slow(v)));

        let frames: Vec<usize> = (0..60)
            .map(|_| {
                benches.tick(&map);
                benches.b[0].frame()
            })
            .collect();
        assert_eq!(frames[..6], [2, 3, 4, 5, 6, 0], "it rolls once, unbroken");
        let bench = benches.b[0];
        assert!(!bench.moving());
        assert!(frames[6..].iter().all(|&f| f == 0), "upright from then on");
        let slid = (bench.y - cy) >> 16;
        assert!((16..=32).contains(&slid), "it slid {slid} px south");
        assert_eq!(bench.angle, 128 - 122, "nearly half a turn anticlockwise");

        // At rest it can be knocked again.
        let hit = benches.hit_vehicle(cx, bench.y - (10 << 16), 128, 12, 6, 2, 0, v);
        assert_eq!(hit.knocked, 1);
        assert_eq!(benches.stat_knocked, 2);
    }

    #[test]
    fn the_side_a_bench_is_struck_on_decides_its_spin() {
        let (cx, cy) = (i64::from(block_centre(11)), i64::from(block_centre(11)));
        // Heading south, west is the car's right.
        for (off, spin) in [(-6, SPIN), (6, -SPIN)] {
            let x = ((cx + (off << 16)) >> 15) as i16;
            let map = flat_road_map(&[(x, (cy >> 15) as i16, 0)]);
            let mut benches = Benches::from_map(&map);
            benches.hit_vehicle(cx, cy - (10 << 16), 128, 12, 6, 2, 0, 4 << 16);
            assert_eq!(benches.b[0].spin, spin, "offset {off}");
        }
    }
}
