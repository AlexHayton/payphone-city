//! Fire hydrants placed by the map that vehicles can smash, sending the
//! sheared-off hydrant tumbling away while leaving a pressurized water geyser
//! squirting at its base and slowing vehicles down.
//!
//! Map startup objects with `remap < 128` and `kind == OBJ_HYDRANT` (`0x66`)
//! are owned by [`Hydrants`] instead of the static sprite batch.

use crate::cars;
use crate::hash::{SimHash, StateHasher};
use crate::map::{SimMap, ground};
use ppc_fixed::trig::{cos, dir16, sin};
use ppc_formats::cmp::StartupObject;

/// Style object index for a Windy City fire hydrant (`0x66`).
pub const OBJ_HYDRANT: u8 = 0x66;

/// Fire hydrant half-size in sim pixels (`16×16` original px = `8×8` sim px).
pub const HYDRANT_MARGIN: i32 = 4;

/// Tumble animation length in 50 Hz ticks when sheared off (6 frames × 3 ticks).
pub const HYDRANT_ANIM_TICKS: i32 = 18;
const HYDRANT_FRAME_TICKS: i32 = 3;
/// Duration in 50 Hz ticks that the broken pipe squirts water (~32 s).
pub const HYDRANT_SPRAY_TICKS: i32 = 1500;
/// Maximum knock speed per tick for a sheared hydrant body (16.16 sim pixels).
const MAX_HYDRANT_SPEED: i64 = 4 << 16;
/// Snap tiny sliding velocities to zero below this threshold.
const REST_VEL: i64 = 4096;

/// Whether a map startup object is a smashable fire hydrant owned by the simulation.
pub fn is_hydrant(o: &StartupObject) -> bool {
    o.remap < 128 && o.kind == OBJ_HYDRANT
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Hydrant {
    /// Original pipe stub position in 16.16 sim pixels (where water geyser erupts).
    pub origin_x: i64,
    pub origin_y: i64,
    /// Current hydrant body position in 16.16 sim pixels.
    pub x: i64,
    pub y: i64,
    pub layer: i32,
    /// Heading in 0..256 steps (0 = north, clockwise).
    pub angle: i32,
    /// Sliding velocity in 16.16 sim pixels per tick.
    pub vx: i64,
    pub vy: i64,
    pub smashed: bool,
    /// Remaining tumble animation ticks while knocking away.
    pub anim: i32,
    /// Remaining pressurized water spray ticks at `(origin_x, origin_y)`.
    pub spray: i32,
}

impl Hydrant {
    /// Sprite frame within [`OBJ_HYDRANT`]:
    /// - `0` intact upright hydrant
    /// - `1..=6` tumbling end-over-end after being sheared off
    /// - settling on `2` (lying flat on its side).
    pub fn frame(self) -> usize {
        if !self.smashed {
            return 0;
        }
        if self.anim > 0 {
            let elapsed = (HYDRANT_ANIM_TICKS - self.anim).max(0);
            1 + ((elapsed / HYDRANT_FRAME_TICKS) as usize % 6)
        } else {
            2
        }
    }

    /// Whether the sheared pipe stub is actively gushing water.
    pub fn spraying(self) -> bool {
        self.smashed && self.spray > 0
    }

    /// Elapsed ticks since the geyser erupted (for animating water plumes).
    pub fn spray_phase(self) -> usize {
        (HYDRANT_SPRAY_TICKS - self.spray).max(0) as usize
    }
}

/// What a vehicle hit among fire hydrants this tick ([`Hydrants::hit_vehicle`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HydrantHit {
    /// Intact hydrants sheared off this tick (heavy cast-iron impact slowdown).
    pub smashed: u32,
    /// Active water geysers the vehicle drove through this tick.
    pub sprayed: u32,
}

impl HydrantHit {
    /// Slow a vehicle's velocity component on hydrant impact / water geyser drag:
    /// each newly sheared cast-iron hydrant costs a third of speed (matching
    /// [`crate::benches::BenchHit::slow`]), and each spraying geyser applies
    /// gentle hydraulic drag (`1/24` per tick).
    pub fn slow(self, v: i64) -> i64 {
        let v = (0..self.smashed).fold(v, |v, _| v - v / 3);
        (0..self.sprayed).fold(v, |v, _| v - v / 24)
    }
}

impl SimHash for Hydrant {
    fn sim_hash(&self, h: &mut StateHasher) {
        h.bytes(&self.origin_x.to_le_bytes());
        h.bytes(&self.origin_y.to_le_bytes());
        h.bytes(&self.x.to_le_bytes());
        h.bytes(&self.y.to_le_bytes());
        h.i32(self.layer);
        h.i32(self.angle);
        h.bytes(&self.vx.to_le_bytes());
        h.bytes(&self.vy.to_le_bytes());
        h.bool(self.smashed);
        h.i32(self.anim);
        h.i32(self.spray);
    }
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Hydrants {
    pub h: Vec<Hydrant>,
    pub stat_smashed: u64,
}

impl Hydrants {
    pub fn new() -> Self {
        Self::default()
    }

    /// Extract all fire hydrants from the map's startup objects.
    pub fn from_map(map: &SimMap) -> Self {
        let h = map
            .cmp()
            .objects
            .iter()
            .filter(|o| is_hydrant(o))
            .map(|o| {
                let height = 6 * 64 - 1 - i32::from(o.z);
                let x = i64::from(o.x) << 15;
                let y = i64::from(o.y) << 15;
                Hydrant {
                    origin_x: x,
                    origin_y: y,
                    x,
                    y,
                    layer: (height >> 6).clamp(0, 5),
                    angle: crate::cars::angle_from_1024(i32::from(o.rotation)),
                    vx: 0,
                    vy: 0,
                    smashed: false,
                    anim: 0,
                    spray: 0,
                }
            })
            .collect();
        Self { h, stat_smashed: 0 }
    }

    /// Advance sheared-off tumbling/sliding hydrants and water spray timers by one 50 Hz tick.
    pub fn tick(&mut self, map: &SimMap) {
        for hyd in &mut self.h {
            if hyd.anim > 0 {
                hyd.anim -= 1;
            }
            if hyd.spray > 0 {
                hyd.spray -= 1;
            }
            if hyd.vx == 0 && hyd.vy == 0 {
                continue;
            }
            let nx = hyd.x + hyd.vx;
            let ny = hyd.y + hyd.vy;
            let (bx, by) = ((nx >> 21) as i32, (ny >> 21) as i32);
            let blocked = !ground::walkable(map.nav_ground(bx, by, hyd.layer))
                || map.wall_cross(hyd.layer, hyd.x as i32, hyd.y as i32, nx as i32, ny as i32)
                || map.trunk_hit_box(hyd.layer, nx as i32, ny as i32, HYDRANT_MARGIN);
            if blocked {
                hyd.vx = 0;
                hyd.vy = 0;
            } else {
                hyd.x = nx;
                hyd.y = ny;
            }
            hyd.vx = (hyd.vx * 7) / 8;
            hyd.vy = (hyd.vy * 7) / 8;
            if hyd.vx.abs() < REST_VEL {
                hyd.vx = 0;
            }
            if hyd.vy.abs() < REST_VEL {
                hyd.vy = 0;
            }
        }
    }

    /// Test a moving vehicle's oriented bounding box against fire hydrants (and
    /// active geyser stubs) on `layer`.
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
    ) -> HydrantHit {
        let reach = i64::from(hl.max(hw) + HYDRANT_MARGIN + 4) << 16;
        let mut hit = HydrantHit::default();
        for hyd in &mut self.h {
            if hyd.layer != layer {
                continue;
            }
            if hyd.spraying()
                && (hyd.origin_x - cx).abs() <= reach
                && (hyd.origin_y - cy).abs() <= reach
                && cars::body_hit(
                    cx,
                    cy,
                    face,
                    hl,
                    hw,
                    hyd.origin_x,
                    hyd.origin_y,
                    HYDRANT_MARGIN,
                )
            {
                hit.sprayed += 1;
            }

            if (hyd.x - cx).abs() > reach || (hyd.y - cy).abs() > reach {
                continue;
            }
            if !cars::body_hit(cx, cy, face, hl, hw, hyd.x, hyd.y, HYDRANT_MARGIN) {
                continue;
            }
            // Don't re-trigger while still tumbling/sliding from a hit.
            if hyd.smashed && (hyd.anim > 0 || hyd.vx != 0 || hyd.vy != 0) {
                continue;
            }
            if !hyd.smashed {
                hyd.smashed = true;
                hyd.anim = HYDRANT_ANIM_TICKS;
                hyd.spray = HYDRANT_SPRAY_TICKS;
                self.stat_smashed += 1;
                hit.smashed += 1;
            } else {
                hyd.anim = HYDRANT_ANIM_TICKS / 2;
            }
            let push_x = (hyd.x - cx) >> 4;
            let push_y = (hyd.y - cy) >> 4;
            let side_x = -v_vy >> 2;
            let side_y = v_vx >> 2;
            let mut kvx =
                (v_vx + (v_vx >> 2) + push_x + side_x).clamp(-MAX_HYDRANT_SPEED, MAX_HYDRANT_SPEED);
            let mut kvy =
                (v_vy + (v_vy >> 2) + push_y + side_y).clamp(-MAX_HYDRANT_SPEED, MAX_HYDRANT_SPEED);
            if kvx == 0 && kvy == 0 {
                kvx = i64::from(sin(face)) << 3;
                kvy = -i64::from(cos(face)) << 3;
            }
            hyd.vx = kvx;
            hyd.vy = kvy;
            hyd.angle = dir16(kvx as i32, kvy as i32);
        }
        hit
    }
}

impl SimHash for Hydrants {
    fn sim_hash(&self, h: &mut StateHasher) {
        h.u32(self.h.len() as u32);
        for hyd in &self.h {
            hyd.sim_hash(h);
        }
        h.bytes(&self.stat_smashed.to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::WallTiles;
    use ppc_fixed::fx::block_centre;
    use ppc_formats::cmp::{Block, Cmp, CmpBuilder};

    fn test_map_with_hydrant(bx: u8, by: u8) -> SimMap {
        let mut b = CmpBuilder::new(1);
        let floor = Block {
            faces: [0, 0, 0, 0, 1],
            ..Block::default()
        };
        let pav = Block {
            type_map: 0x30,
            ..Block::default()
        };
        for y in (by.saturating_sub(2))..=(by + 2) {
            for x in (bx.saturating_sub(2))..=(bx + 2) {
                b.set(x, y, 2, floor);
                b.set(x, y, 3, pav);
            }
        }
        b.object(StartupObject {
            x: i16::from(bx) * 64 + 32,
            y: i16::from(by) * 64 + 32,
            z: 6 * 64 - 1 - 3 * 64,
            kind: OBJ_HYDRANT,
            remap: 0,
            rotation: 0,
            pitch: 0,
            roll: 0,
        });
        SimMap::new(Cmp::parse(&b.build()).unwrap(), WallTiles::NONE)
    }

    #[test]
    fn from_map_extracts_hydrant_at_layer_and_origin() {
        let map = test_map_with_hydrant(10, 10);
        let hyds = Hydrants::from_map(&map);
        assert_eq!(hyds.h.len(), 1);
        let h = hyds.h[0];
        assert_eq!(h.origin_x, i64::from(block_centre(10)));
        assert_eq!(h.origin_y, i64::from(block_centre(10)));
        assert_eq!(h.x, h.origin_x);
        assert_eq!(h.y, h.origin_y);
        assert_eq!(h.layer, 3);
        assert!(!h.smashed);
        assert!(!h.spraying());
        assert_eq!(h.frame(), 0);
    }

    #[test]
    fn smashing_hydrant_slows_car_and_starts_water_geyser() {
        let map = test_map_with_hydrant(10, 10);
        let mut hyds = Hydrants::from_map(&map);
        let cx = i64::from(block_centre(10));
        let cy = i64::from(block_centre(10));

        let hit = hyds.hit_vehicle(cx, cy, 64, 14, 7, 3, 2 << 16, 0);
        assert_eq!(hit.smashed, 1);
        assert_eq!(hyds.stat_smashed, 1);
        assert_eq!(hit.slow(3 << 16), 2 << 16, "1/3 speed reduction on smash");

        let h = hyds.h[0];
        assert!(h.smashed);
        assert!(h.spraying());
        assert_eq!(h.spray, HYDRANT_SPRAY_TICKS);
        assert_eq!(h.frame(), 1);

        // Advance simulation ticks: sheared hydrant body slides away while origin keeps spraying
        for _ in 0..10 {
            hyds.tick(&map);
        }
        assert!(hyds.h[0].x != hyds.h[0].origin_x || hyds.h[0].y != hyds.h[0].origin_y);
        assert_eq!(hyds.h[0].spray, HYDRANT_SPRAY_TICKS - 10);
        assert_eq!(hyds.h[0].spray_phase(), 10);

        // Driving back over the geyser origin applies water drag without re-smashing
        let drag = hyds.hit_vehicle(cx, cy, 64, 14, 7, 3, 2 << 16, 0);
        assert_eq!(drag.smashed, 0);
        assert_eq!(drag.sprayed, 1);
        assert!(drag.slow(24 << 16) < 24 << 16);
    }
}
