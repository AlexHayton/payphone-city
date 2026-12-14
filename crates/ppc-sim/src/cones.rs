//! Street cones placed by the map that vehicles can knock over.
//!
//! Map startup objects with `remap < 128` and `kind == OBJ_CONE` (`4`) are
//! owned by [`Cones`] instead of the static sprite batch so vehicles (both
//! player-driven and traffic) can knock them over and send them sliding.

use crate::cars;
use crate::hash::{SimHash, StateHasher};
use crate::map::{SimMap, ground};
use ppc_fixed::trig::{cos, dir16, sin};
use ppc_formats::cmp::StartupObject;

/// Style object index for a traffic cone (`STYLE001`–`003` object `0x04`).
pub const OBJ_CONE: u8 = 4;

/// Cone half-size in sim pixels (`8×8` original px = `4×4` sim px).
pub const CONE_MARGIN: i32 = 2;

/// Tumble animation length in 50 Hz ticks when knocked over.
pub const CONE_ANIM_TICKS: i32 = 12;
const CONE_FRAME_TICKS: i32 = 3;
/// Maximum knock speed per tick in 16.16 sim pixels.
const MAX_KNOCK_SPEED: i64 = 5 << 16;
/// Snap tiny sliding velocities to zero below this threshold.
const REST_VEL: i64 = 4096;

/// Whether a map startup object is a traffic cone owned by the simulation.
pub fn is_cone(o: &StartupObject) -> bool {
    o.remap < 128 && o.kind == OBJ_CONE
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Cone {
    /// Position in 16.16 sim pixels.
    pub x: i64,
    pub y: i64,
    pub layer: i32,
    /// Heading in 0..256 steps (0 = north, clockwise).
    pub angle: i32,
    /// Sliding velocity in 16.16 sim pixels per tick.
    pub vx: i64,
    pub vy: i64,
    pub knocked: bool,
    /// Remaining tumble animation ticks while knocking over.
    pub anim: i32,
}

impl Cone {
    /// Sprite frame within [`OBJ_CONE`]: `0` upright, `1..=4` tumbling,
    /// settling on `1` (lying flat on its side).
    pub fn frame(self) -> usize {
        if !self.knocked {
            return 0;
        }
        if self.anim > 0 {
            let elapsed = (CONE_ANIM_TICKS - self.anim).max(0);
            1 + ((elapsed / CONE_FRAME_TICKS) as usize % 4)
        } else {
            1
        }
    }
}

impl SimHash for Cone {
    fn sim_hash(&self, h: &mut StateHasher) {
        h.bytes(&self.x.to_le_bytes());
        h.bytes(&self.y.to_le_bytes());
        h.i32(self.layer);
        h.i32(self.angle);
        h.bytes(&self.vx.to_le_bytes());
        h.bytes(&self.vy.to_le_bytes());
        h.bool(self.knocked);
        h.i32(self.anim);
    }
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Cones {
    pub c: Vec<Cone>,
    pub stat_knocked: u64,
}

impl Cones {
    pub fn new() -> Self {
        Self::default()
    }

    /// Extract all cones from the map's startup objects.
    pub fn from_map(map: &SimMap) -> Self {
        let c = map
            .cmp()
            .objects
            .iter()
            .filter(|o| is_cone(o))
            .map(|o| {
                let height = 6 * 64 - 1 - i32::from(o.z);
                Cone {
                    x: i64::from(o.x) << 15,
                    y: i64::from(o.y) << 15,
                    layer: (height >> 6).clamp(0, 5),
                    angle: crate::cars::angle_from_1024(i32::from(o.rotation)),
                    vx: 0,
                    vy: 0,
                    knocked: false,
                    anim: 0,
                }
            })
            .collect();
        Self { c, stat_knocked: 0 }
    }

    /// Advance sliding cones and tumble animations by one 50 Hz tick.
    pub fn tick(&mut self, map: &SimMap) {
        for cone in &mut self.c {
            if cone.anim > 0 {
                cone.anim -= 1;
            }
            if cone.vx == 0 && cone.vy == 0 {
                continue;
            }
            let nx = cone.x + cone.vx;
            let ny = cone.y + cone.vy;
            let (bx, by) = ((nx >> 21) as i32, (ny >> 21) as i32);
            let blocked = !ground::walkable(map.nav_ground(bx, by, cone.layer))
                || map.wall_cross(
                    cone.layer,
                    cone.x as i32,
                    cone.y as i32,
                    nx as i32,
                    ny as i32,
                )
                || map.trunk_hit_box(cone.layer, nx as i32, ny as i32, CONE_MARGIN);
            if blocked {
                cone.vx = 0;
                cone.vy = 0;
            } else {
                cone.x = nx;
                cone.y = ny;
            }
            cone.vx = (cone.vx * 7) / 8;
            cone.vy = (cone.vy * 7) / 8;
            if cone.vx.abs() < REST_VEL {
                cone.vx = 0;
            }
            if cone.vy.abs() < REST_VEL {
                cone.vy = 0;
            }
        }
    }

    /// Test a moving vehicle's oriented bounding box against cones on `layer`.
    /// Returns the number of newly knocked-over cones.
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
    ) -> usize {
        let reach = i64::from(hl.max(hw) + CONE_MARGIN + 4) << 16;
        let mut newly_knocked = 0;
        for cone in &mut self.c {
            if cone.layer != layer {
                continue;
            }
            if (cone.x - cx).abs() > reach || (cone.y - cy).abs() > reach {
                continue;
            }
            if !cars::body_hit(cx, cy, face, hl, hw, cone.x, cone.y, CONE_MARGIN) {
                continue;
            }
            // Don't re-trigger while the cone is still tumbling/sliding from a hit.
            if cone.knocked && (cone.anim > 0 || cone.vx != 0 || cone.vy != 0) {
                continue;
            }
            if !cone.knocked {
                cone.knocked = true;
                cone.anim = CONE_ANIM_TICKS;
                self.stat_knocked += 1;
                newly_knocked += 1;
            } else {
                cone.anim = CONE_ANIM_TICKS / 2;
            }
            let push_x = (cone.x - cx) >> 4;
            let push_y = (cone.y - cy) >> 4;
            let mut kvx = (v_vx + push_x).clamp(-MAX_KNOCK_SPEED, MAX_KNOCK_SPEED);
            let mut kvy = (v_vy + push_y).clamp(-MAX_KNOCK_SPEED, MAX_KNOCK_SPEED);
            if kvx == 0 && kvy == 0 {
                kvx = i64::from(sin(face)) << 3;
                kvy = -i64::from(cos(face)) << 3;
            }
            cone.vx = kvx;
            cone.vy = kvy;
            cone.angle = dir16(kvx as i32, kvy as i32);
        }
        newly_knocked
    }
}

impl SimHash for Cones {
    fn sim_hash(&self, h: &mut StateHasher) {
        h.u32(self.c.len() as u32);
        for cone in &self.c {
            cone.sim_hash(h);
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

    fn flat_road_map(cones: &[(i16, i16)]) -> SimMap {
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
        for &(ox, oy) in cones {
            b.object(StartupObject {
                x: ox,
                y: oy,
                z: 255,
                kind: OBJ_CONE,
                remap: 0,
                rotation: 0,
                pitch: 0,
                roll: 0,
            });
        }
        // A parked car whose model happens to be 4 (remap >= 128) is not a cone.
        b.object(StartupObject {
            x: 10 * 64,
            y: 10 * 64,
            z: 255,
            kind: OBJ_CONE,
            remap: 128,
            rotation: 0,
            pitch: 0,
            roll: 0,
        });
        SimMap::new(Cmp::parse(&b.build()).unwrap(), WallTiles::NONE)
    }

    #[test]
    fn vehicle_knocks_cone_over_and_it_slides_to_rest() {
        let cx = block_centre(11);
        let cy = block_centre(11);
        let map = flat_road_map(&[((cx >> 15) as i16, (cy >> 15) as i16)]);
        let mut cones = Cones::from_map(&map);
        assert_eq!(cones.c.len(), 1);
        assert_eq!(cones.c[0].frame(), 0);
        assert!(!cones.c[0].knocked);

        let hit = cones.hit_vehicle(
            i64::from(cx),
            i64::from(cy),
            64, // east
            12,
            6,
            2,
            3 << 16,
            0,
        );
        assert_eq!(hit, 1);
        assert!(cones.c[0].knocked);
        assert_eq!(cones.stat_knocked, 1);
        assert!((1..=4).contains(&cones.c[0].frame()));

        let start_x = cones.c[0].x;
        for _ in 0..60 {
            cones.tick(&map);
        }
        assert!(cones.c[0].x > start_x, "cone should have slid east");
        assert_eq!(cones.c[0].vx, 0);
        assert_eq!(cones.c[0].vy, 0);
        assert_eq!(cones.c[0].anim, 0);
        assert_eq!(cones.c[0].frame(), 1);
    }
}
