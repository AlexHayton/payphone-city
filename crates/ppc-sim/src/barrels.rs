//! Green barrels placed by the map that vehicles can knock over.
//!
//! Map startup objects with `remap < 128` and `kind == OBJ_BARREL` (`69`,
//! `0x45`) are owned by [`Barrels`] instead of the static sprite batch so
//! moving vehicles (both player-driven and traffic) can knock them over and
//! send them tumbling across the street.

use crate::cars;
use crate::hash::{SimHash, StateHasher};
use crate::map::{SimMap, ground};
use ppc_fixed::trig::{cos, dir16, sin};
use ppc_formats::cmp::StartupObject;

/// Style object index for a green barrel (`STYLE001`–`003` object `0x45`).
pub const OBJ_BARREL: u8 = 69;

/// Barrel half-size in sim pixels (`16×16` original px = `8×8` sim px).
pub const BARREL_MARGIN: i32 = 4;

/// Tumble animation length in 50 Hz ticks when knocked over (6 frames × 3 ticks).
pub const BARREL_ANIM_TICKS: i32 = 18;
const BARREL_FRAME_TICKS: i32 = 3;
/// Maximum knock speed per tick in 16.16 sim pixels.
const MAX_KNOCK_SPEED: i64 = 4 << 16;
/// Snap tiny sliding velocities to zero below this threshold.
const REST_VEL: i64 = 4096;

/// Whether a map startup object is a green barrel owned by the simulation.
pub fn is_barrel(o: &StartupObject) -> bool {
    o.remap < 128 && o.kind == OBJ_BARREL
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Barrel {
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

impl Barrel {
    /// Sprite frame within [`OBJ_BARREL`]: `0` upright, `1..=6` tumbling
    /// end-over-end, settling on `2` (lying flat on its side).
    pub fn frame(self) -> usize {
        if !self.knocked {
            return 0;
        }
        if self.anim > 0 {
            let elapsed = (BARREL_ANIM_TICKS - self.anim).max(0);
            1 + ((elapsed / BARREL_FRAME_TICKS) as usize % 6)
        } else {
            2
        }
    }
}

impl SimHash for Barrel {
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
pub struct Barrels {
    pub b: Vec<Barrel>,
    pub stat_knocked: u64,
}

impl Barrels {
    pub fn new() -> Self {
        Self::default()
    }

    /// Extract all green barrels from the map's startup objects.
    pub fn from_map(map: &SimMap) -> Self {
        let b = map
            .cmp()
            .objects
            .iter()
            .filter(|o| is_barrel(o))
            .map(|o| {
                let height = 6 * 64 - 1 - i32::from(o.z);
                Barrel {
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
        Self { b, stat_knocked: 0 }
    }

    /// Advance sliding barrels and tumble animations by one 50 Hz tick.
    pub fn tick(&mut self, map: &SimMap) {
        for barrel in &mut self.b {
            if barrel.anim > 0 {
                barrel.anim -= 1;
            }
            if barrel.vx == 0 && barrel.vy == 0 {
                continue;
            }
            let nx = barrel.x + barrel.vx;
            let ny = barrel.y + barrel.vy;
            let (bx, by) = ((nx >> 21) as i32, (ny >> 21) as i32);
            let blocked = !ground::walkable(map.nav_ground(bx, by, barrel.layer))
                || map.wall_cross(
                    barrel.layer,
                    barrel.x as i32,
                    barrel.y as i32,
                    nx as i32,
                    ny as i32,
                )
                || map.trunk_hit_box(barrel.layer, nx as i32, ny as i32, BARREL_MARGIN);
            if blocked {
                barrel.vx = 0;
                barrel.vy = 0;
            } else {
                barrel.x = nx;
                barrel.y = ny;
            }
            barrel.vx = (barrel.vx * 7) / 8;
            barrel.vy = (barrel.vy * 7) / 8;
            if barrel.vx.abs() < REST_VEL {
                barrel.vx = 0;
            }
            if barrel.vy.abs() < REST_VEL {
                barrel.vy = 0;
            }
        }
    }

    /// Test a moving vehicle's oriented bounding box against barrels on `layer`.
    /// Returns the number of newly knocked-over barrels.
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
        let reach = i64::from(hl.max(hw) + BARREL_MARGIN + 4) << 16;
        let mut newly_knocked = 0;
        for barrel in &mut self.b {
            if barrel.layer != layer {
                continue;
            }
            if (barrel.x - cx).abs() > reach || (barrel.y - cy).abs() > reach {
                continue;
            }
            if !cars::body_hit(cx, cy, face, hl, hw, barrel.x, barrel.y, BARREL_MARGIN) {
                continue;
            }
            // Don't re-trigger while the barrel is still tumbling/sliding from a hit.
            if barrel.knocked && (barrel.anim > 0 || barrel.vx != 0 || barrel.vy != 0) {
                continue;
            }
            if !barrel.knocked {
                barrel.knocked = true;
                barrel.anim = BARREL_ANIM_TICKS;
                self.stat_knocked += 1;
                newly_knocked += 1;
            } else {
                barrel.anim = BARREL_ANIM_TICKS / 2;
            }
            let push_x = (barrel.x - cx) >> 5;
            let push_y = (barrel.y - cy) >> 5;
            let mut kvx = (v_vx + push_x).clamp(-MAX_KNOCK_SPEED, MAX_KNOCK_SPEED);
            let mut kvy = (v_vy + push_y).clamp(-MAX_KNOCK_SPEED, MAX_KNOCK_SPEED);
            if kvx == 0 && kvy == 0 {
                kvx = i64::from(sin(face)) << 2;
                kvy = -i64::from(cos(face)) << 2;
            }
            barrel.vx = kvx;
            barrel.vy = kvy;
            barrel.angle = dir16(kvx as i32, kvy as i32);
        }
        newly_knocked
    }
}

impl SimHash for Barrels {
    fn sim_hash(&self, h: &mut StateHasher) {
        h.u32(self.b.len() as u32);
        for barrel in &self.b {
            barrel.sim_hash(h);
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

    fn flat_road_map(barrels: &[(i16, i16)]) -> SimMap {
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
        for &(ox, oy) in barrels {
            b.object(StartupObject {
                x: ox,
                y: oy,
                z: 255,
                kind: OBJ_BARREL,
                remap: 0,
                rotation: 0,
                pitch: 0,
                roll: 0,
            });
        }
        // A parked car whose model happens to be 69 (remap >= 128) is not a barrel.
        b.object(StartupObject {
            x: 10 * 64,
            y: 10 * 64,
            z: 255,
            kind: OBJ_BARREL,
            remap: 128,
            rotation: 0,
            pitch: 0,
            roll: 0,
        });
        SimMap::new(Cmp::parse(&b.build()).unwrap(), WallTiles::NONE)
    }

    #[test]
    fn vehicle_knocks_barrel_over_and_it_slides_to_rest() {
        let cx = block_centre(11);
        let cy = block_centre(11);
        let map = flat_road_map(&[((cx >> 15) as i16, (cy >> 15) as i16)]);
        let mut barrels = Barrels::from_map(&map);
        assert_eq!(barrels.b.len(), 1);
        assert_eq!(barrels.b[0].frame(), 0);
        assert!(!barrels.b[0].knocked);

        let hit = barrels.hit_vehicle(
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
        assert!(barrels.b[0].knocked);
        assert_eq!(barrels.stat_knocked, 1);
        assert!((1..=6).contains(&barrels.b[0].frame()));

        let start_x = barrels.b[0].x;
        for _ in 0..60 {
            barrels.tick(&map);
        }
        assert!(barrels.b[0].x > start_x, "barrel should have slid east");
        assert_eq!(barrels.b[0].vx, 0);
        assert_eq!(barrels.b[0].vy, 0);
        assert_eq!(barrels.b[0].anim, 0);
        assert_eq!(barrels.b[0].frame(), 2);
    }
}
