//! Street trash cans and their lids placed by the map that vehicles can knock over.
//!
//! In `STYLE001`–`003`, trash cans are placed as a body (`OBJ_BIN`, kind `3`)
//! often topped with a separate lid (`OBJ_BIN_LID`, kind `2`). Map startup
//! objects with `remap < 128` and `kind == OBJ_BIN | OBJ_BIN_LID` are owned by
//! [`Bins`] instead of the static sprite batch so moving vehicles (both
//! player-driven and traffic) can knock them over and send cans and lids
//! tumbling across the street.

use crate::cars;
use crate::hash::{SimHash, StateHasher};
use crate::map::{SimMap, ground};
use ppc_fixed::trig::{cos, dir16, sin};
use ppc_formats::cmp::StartupObject;

/// Style object index for a trash can lid (`STYLE001`–`003` object `0x02`).
pub const OBJ_BIN_LID: u8 = 2;
/// Style object index for a trash can body (`STYLE001`–`003` object `0x03`).
pub const OBJ_BIN: u8 = 3;

/// Trash can body half-size in sim pixels (`16×16` original px = `8×8` sim px).
pub const BIN_MARGIN: i32 = 4;
/// Trash can lid half-size in sim pixels (`13×13` original px ≈ `6×6` sim px).
pub const BIN_LID_MARGIN: i32 = 3;

/// Tumble animation length in 50 Hz ticks when knocked over (6 frames × 3 ticks).
pub const BIN_ANIM_TICKS: i32 = 18;
const BIN_FRAME_TICKS: i32 = 3;
/// Maximum knock speed per tick for a trash can body (16.16 sim pixels).
const MAX_BIN_SPEED: i64 = 4 << 16;
/// Maximum knock speed per tick for a lighter trash can lid (16.16 sim pixels).
const MAX_LID_SPEED: i64 = 5 << 16;
/// Snap tiny sliding velocities to zero below this threshold.
const REST_VEL: i64 = 4096;

/// Whether a map startup object is a trash can or lid owned by the simulation.
pub fn is_bin(o: &StartupObject) -> bool {
    o.remap < 128 && matches!(o.kind, OBJ_BIN_LID | OBJ_BIN)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Bin {
    /// Position in 16.16 sim pixels.
    pub x: i64,
    pub y: i64,
    pub layer: i32,
    /// Original startup object kind (`OBJ_BIN` = `3` or `OBJ_BIN_LID` = `2`).
    pub kind: u8,
    /// Heading in 0..256 steps (0 = north, clockwise).
    pub angle: i32,
    /// Sliding velocity in 16.16 sim pixels per tick.
    pub vx: i64,
    pub vy: i64,
    pub knocked: bool,
    /// Remaining tumble animation ticks while knocking over.
    pub anim: i32,
}

impl Bin {
    /// Whether this entry is a trash can lid rather than the can body.
    pub fn is_lid(self) -> bool {
        self.kind == OBJ_BIN_LID
    }

    /// Collision half-size in sim pixels.
    pub fn margin(self) -> i32 {
        if self.is_lid() {
            BIN_LID_MARGIN
        } else {
            BIN_MARGIN
        }
    }

    /// Sprite frame within `self.kind`:
    /// - `0` upright
    /// - `1..=6` tumbling end-over-end while knocked
    /// - settling on `1` for [`OBJ_BIN`] (can lying flat on its side) or
    ///   `3` for [`OBJ_BIN_LID`] (lid lying upside-down on the ground).
    pub fn frame(self) -> usize {
        if !self.knocked {
            return 0;
        }
        if self.anim > 0 {
            let elapsed = (BIN_ANIM_TICKS - self.anim).max(0);
            1 + ((elapsed / BIN_FRAME_TICKS) as usize % 6)
        } else if self.is_lid() {
            3
        } else {
            1
        }
    }
}

impl SimHash for Bin {
    fn sim_hash(&self, h: &mut StateHasher) {
        h.bytes(&self.x.to_le_bytes());
        h.bytes(&self.y.to_le_bytes());
        h.i32(self.layer);
        h.u8(self.kind);
        h.i32(self.angle);
        h.bytes(&self.vx.to_le_bytes());
        h.bytes(&self.vy.to_le_bytes());
        h.bool(self.knocked);
        h.i32(self.anim);
    }
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Bins {
    pub b: Vec<Bin>,
    pub stat_knocked: u64,
}

impl Bins {
    pub fn new() -> Self {
        Self::default()
    }

    /// Extract all trash cans and lids from the map's startup objects.
    pub fn from_map(map: &SimMap) -> Self {
        let b = map
            .cmp()
            .objects
            .iter()
            .filter(|o| is_bin(o))
            .map(|o| {
                let height = 6 * 64 - 1 - i32::from(o.z);
                Bin {
                    x: i64::from(o.x) << 15,
                    y: i64::from(o.y) << 15,
                    layer: (height >> 6).clamp(0, 5),
                    kind: o.kind,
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

    /// Advance sliding trash cans/lids and tumble animations by one 50 Hz tick.
    pub fn tick(&mut self, map: &SimMap) {
        for bin in &mut self.b {
            if bin.anim > 0 {
                bin.anim -= 1;
            }
            if bin.vx == 0 && bin.vy == 0 {
                continue;
            }
            let nx = bin.x + bin.vx;
            let ny = bin.y + bin.vy;
            let (bx, by) = ((nx >> 21) as i32, (ny >> 21) as i32);
            let blocked = !ground::walkable(map.nav_ground(bx, by, bin.layer))
                || map.wall_cross(bin.layer, bin.x as i32, bin.y as i32, nx as i32, ny as i32)
                || map.trunk_hit_box(bin.layer, nx as i32, ny as i32, bin.margin());
            if blocked {
                bin.vx = 0;
                bin.vy = 0;
            } else {
                bin.x = nx;
                bin.y = ny;
            }
            bin.vx = (bin.vx * 7) / 8;
            bin.vy = (bin.vy * 7) / 8;
            if bin.vx.abs() < REST_VEL {
                bin.vx = 0;
            }
            if bin.vy.abs() < REST_VEL {
                bin.vy = 0;
            }
        }
    }

    /// Test a moving vehicle's oriented bounding box against trash cans and lids
    /// on `layer`. Returns the number of newly knocked-over objects.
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
        let reach = i64::from(hl.max(hw) + BIN_MARGIN + 4) << 16;
        let mut newly_knocked = 0;
        for bin in &mut self.b {
            if bin.layer != layer {
                continue;
            }
            if (bin.x - cx).abs() > reach || (bin.y - cy).abs() > reach {
                continue;
            }
            if !cars::body_hit(cx, cy, face, hl, hw, bin.x, bin.y, bin.margin()) {
                continue;
            }
            // Don't re-trigger while still tumbling/sliding from a hit.
            if bin.knocked && (bin.anim > 0 || bin.vx != 0 || bin.vy != 0) {
                continue;
            }
            if !bin.knocked {
                bin.knocked = true;
                bin.anim = BIN_ANIM_TICKS;
                self.stat_knocked += 1;
                newly_knocked += 1;
            } else {
                bin.anim = BIN_ANIM_TICKS / 2;
            }
            let push_x = (bin.x - cx) >> 4;
            let push_y = (bin.y - cy) >> 4;
            let (max_speed, mut kvx, mut kvy) = if bin.is_lid() {
                // Give the lighter lid a slightly faster, off-axis kick so it
                // separates from the trash can body as both tumble away.
                let side_x = -v_vy >> 2;
                let side_y = v_vx >> 2;
                (
                    MAX_LID_SPEED,
                    v_vx + (v_vx >> 2) + push_x + side_x,
                    v_vy + (v_vy >> 2) + push_y + side_y,
                )
            } else {
                (MAX_BIN_SPEED, v_vx + push_x, v_vy + push_y)
            };
            kvx = kvx.clamp(-max_speed, max_speed);
            kvy = kvy.clamp(-max_speed, max_speed);
            if kvx == 0 && kvy == 0 {
                kvx = i64::from(sin(face)) << 3;
                kvy = -i64::from(cos(face)) << 3;
            }
            bin.vx = kvx;
            bin.vy = kvy;
            bin.angle = dir16(kvx as i32, kvy as i32);
        }
        newly_knocked
    }
}

impl SimHash for Bins {
    fn sim_hash(&self, h: &mut StateHasher) {
        h.u32(self.b.len() as u32);
        for bin in &self.b {
            bin.sim_hash(h);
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

    fn flat_road_map(items: &[(i16, i16, u8)]) -> SimMap {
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
        for &(ox, oy, kind) in items {
            b.object(StartupObject {
                x: ox,
                y: oy,
                z: 255,
                kind,
                remap: 0,
                rotation: 0,
                pitch: 0,
                roll: 0,
            });
        }
        // A parked car whose model happens to be 3 (remap >= 128) is not a trash can.
        b.object(StartupObject {
            x: 10 * 64,
            y: 10 * 64,
            z: 255,
            kind: OBJ_BIN,
            remap: 128,
            rotation: 0,
            pitch: 0,
            roll: 0,
        });
        SimMap::new(Cmp::parse(&b.build()).unwrap(), WallTiles::NONE)
    }

    #[test]
    fn vehicle_knocks_trash_can_and_lid_over_and_they_separate() {
        let cx = block_centre(11);
        let cy = block_centre(11);
        let ox = (cx >> 15) as i16;
        let oy = (cy >> 15) as i16;
        let map = flat_road_map(&[(ox, oy, OBJ_BIN), (ox, oy, OBJ_BIN_LID)]);
        let mut bins = Bins::from_map(&map);
        assert_eq!(bins.b.len(), 2);
        assert_eq!(bins.b[0].frame(), 0);
        assert_eq!(bins.b[1].frame(), 0);

        let hit = bins.hit_vehicle(
            i64::from(cx),
            i64::from(cy),
            64, // east
            12,
            6,
            2,
            3 << 16,
            0,
        );
        assert_eq!(hit, 2);
        assert!(bins.b[0].knocked);
        assert!(bins.b[1].knocked);
        assert_eq!(bins.stat_knocked, 2);
        assert!((1..=6).contains(&bins.b[0].frame()));
        assert!((1..=6).contains(&bins.b[1].frame()));

        let start_x = bins.b[0].x;
        for _ in 0..60 {
            bins.tick(&map);
        }
        assert!(bins.b[0].x > start_x, "trash can should have slid east");
        assert!(bins.b[1].x > start_x, "lid should have slid east");
        assert_ne!(
            (bins.b[0].x, bins.b[0].y),
            (bins.b[1].x, bins.b[1].y),
            "lid should separate from the trash can body"
        );
        assert_eq!(bins.b[0].vx, 0);
        assert_eq!(bins.b[0].vy, 0);
        assert_eq!(bins.b[0].anim, 0);
        assert_eq!(bins.b[0].frame(), 1);
        assert_eq!(bins.b[1].frame(), 3);
    }
}
