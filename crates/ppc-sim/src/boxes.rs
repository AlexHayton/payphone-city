//! Wooden crates placed by the map that vehicles smash when they run into them.
//!
//! Map startup objects with `remap < 128` and `kind == OBJ_CRATE_STACK`
//! (`0x59`) are owned by [`Crates`] instead of the static sprite batch. A
//! moving vehicle that touches an intact one splinters it: the one-shot
//! `OBJ_CRATE_SMASH` (`0x5d`) animation plays (the same 12 frames, at the
//! same pace, as a weapon crate's, `pickups::CRATE_SMASH_FRAMES`) and then
//! its last frame stays on the ground as debris. The original's exact behaviour is not measured; this
//! follows the other map props (`barrels`, `cones`, `bins`).

use crate::cars;
use crate::hash::{SimHash, StateHasher};
use crate::map::SimMap;
use crate::pickups::{CRATE_SMASH_FRAMES, CRATE_SMASH_LIFE, CRATE_SMASH_TICKS};
use ppc_formats::cmp::StartupObject;

/// Style object index for a crate stack (`STYLE001`–`003` object `0x59`).
pub const OBJ_CRATE_STACK: u8 = 0x59;
/// Style object index for its smash animation (`0x5d`, 13 frames).
pub const OBJ_CRATE_SMASH: usize = 0x5d;

/// Half-size in sim pixels (`27×25` original px is about `13×12` sim px; a
/// little less so a car must really touch it).
pub const CRATE_MARGIN: i32 = 6;

/// Whether a map startup object is a crate stack owned by the simulation.
pub fn is_crate(o: &StartupObject) -> bool {
    o.remap < 128 && o.kind == OBJ_CRATE_STACK
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Crate {
    /// Position in 16.16 sim pixels.
    pub x: i64,
    pub y: i64,
    pub layer: i32,
    /// Heading in 0..256 steps (0 = north, clockwise).
    pub angle: i32,
    /// Smashed: the animation runs for [`CRATE_SMASH_LIFE`] ticks, then the debris stays.
    pub smashed: bool,
    /// Remaining 50 Hz ticks of the smash animation.
    pub left: i32,
}

impl Crate {
    /// Intact and in the way.
    pub fn intact(self) -> bool {
        !self.smashed
    }

    /// Frame of [`OBJ_CRATE_SMASH`] (`1..=12`) once smashed: the splinters
    /// play, and the last frame stays on the ground as debris.
    pub fn smash_frame(self) -> Option<usize> {
        if !self.smashed {
            return None;
        }
        if self.left <= 0 {
            return Some(CRATE_SMASH_FRAMES);
        }
        let elapsed = (CRATE_SMASH_LIFE - self.left).max(0);
        let f = (elapsed / CRATE_SMASH_TICKS).clamp(0, CRATE_SMASH_FRAMES as i32 - 1) as usize;
        Some(f + 1)
    }
}

impl SimHash for Crate {
    fn sim_hash(&self, h: &mut StateHasher) {
        h.bytes(&self.x.to_le_bytes());
        h.bytes(&self.y.to_le_bytes());
        h.i32(self.layer);
        h.i32(self.angle);
        h.bool(self.smashed);
        h.i32(self.left);
    }
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Crates {
    pub c: Vec<Crate>,
    pub stat_smashed: u64,
}

impl Crates {
    pub fn new() -> Self {
        Self::default()
    }

    /// Extract every crate stack from the map's startup objects.
    pub fn from_map(map: &SimMap) -> Self {
        let c = map
            .cmp()
            .objects
            .iter()
            .filter(|o| is_crate(o))
            .map(|o| {
                let height = 6 * 64 - 1 - i32::from(o.z);
                Crate {
                    x: i64::from(o.x) << 15,
                    y: i64::from(o.y) << 15,
                    layer: (height >> 6).clamp(0, 5),
                    angle: crate::cars::angle_from_1024(i32::from(o.rotation)),
                    smashed: false,
                    left: 0,
                }
            })
            .collect();
        Self { c, stat_smashed: 0 }
    }

    /// Advance the smash animations by one 50 Hz tick.
    pub fn tick(&mut self) {
        for c in &mut self.c {
            if c.smashed && c.left > 0 {
                c.left -= 1;
            }
        }
    }

    /// Test a moving vehicle's oriented bounding box against the intact
    /// crates on `layer`. Returns the number newly smashed.
    pub fn hit_vehicle(
        &mut self,
        cx: i64,
        cy: i64,
        face: i32,
        hl: i32,
        hw: i32,
        layer: i32,
    ) -> usize {
        let reach = i64::from(hl.max(hw) + CRATE_MARGIN + 4) << 16;
        let mut smashed = 0;
        for c in &mut self.c {
            if c.smashed || c.layer != layer {
                continue;
            }
            if (c.x - cx).abs() > reach || (c.y - cy).abs() > reach {
                continue;
            }
            if !cars::body_hit(cx, cy, face, hl, hw, c.x, c.y, CRATE_MARGIN) {
                continue;
            }
            c.smashed = true;
            c.left = CRATE_SMASH_LIFE;
            self.stat_smashed += 1;
            smashed += 1;
        }
        smashed
    }
}

impl SimHash for Crates {
    fn sim_hash(&self, h: &mut StateHasher) {
        h.u32(self.c.len() as u32);
        for c in &self.c {
            c.sim_hash(h);
        }
        h.bytes(&self.stat_smashed.to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{WallTiles, ground};
    use ppc_fixed::fx::block_centre;
    use ppc_formats::cmp::{Block, Cmp, CmpBuilder};

    fn flat_road_map(crates: &[(i16, i16)]) -> SimMap {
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
        for &(ox, oy) in crates {
            b.object(StartupObject {
                x: ox,
                y: oy,
                z: 255,
                kind: OBJ_CRATE_STACK,
                remap: 0,
                rotation: 0,
                pitch: 0,
                roll: 0,
            });
        }
        // A parked car whose model happens to be 0x59 (remap >= 128) is not a crate.
        b.object(StartupObject {
            x: 10 * 64,
            y: 10 * 64,
            z: 255,
            kind: OBJ_CRATE_STACK,
            remap: 128,
            rotation: 0,
            pitch: 0,
            roll: 0,
        });
        SimMap::new(Cmp::parse(&b.build()).unwrap(), WallTiles::NONE)
    }

    #[test]
    fn vehicle_smashes_a_crate_and_the_splinters_play_out() {
        let cx = block_centre(11);
        let cy = block_centre(11);
        let map = flat_road_map(&[((cx >> 15) as i16, (cy >> 15) as i16)]);
        let mut crates = Crates::from_map(&map);
        assert_eq!(crates.c.len(), 1);
        assert!(crates.c[0].intact());
        assert_eq!(crates.c[0].smash_frame(), None);

        let hit = crates.hit_vehicle(i64::from(cx), i64::from(cy), 64, 12, 6, 2);
        assert_eq!(hit, 1);
        assert_eq!(crates.stat_smashed, 1);
        assert!(!crates.c[0].intact());
        assert_eq!(crates.c[0].smash_frame(), Some(1));
        // A second pass does not smash it again.
        assert_eq!(
            crates.hit_vehicle(i64::from(cx), i64::from(cy), 64, 12, 6, 2),
            0
        );

        let mut last = 1;
        for _ in 0..CRATE_SMASH_LIFE {
            crates.tick();
            if let Some(f) = crates.c[0].smash_frame() {
                assert!(f >= last && f <= CRATE_SMASH_FRAMES);
                last = f;
            }
        }
        assert_eq!(last, CRATE_SMASH_FRAMES);
        // The debris stays.
        assert_eq!(crates.c[0].smash_frame(), Some(CRATE_SMASH_FRAMES));
    }

    #[test]
    fn a_vehicle_on_another_layer_or_far_away_leaves_it_alone() {
        let cx = block_centre(11);
        let cy = block_centre(11);
        let map = flat_road_map(&[((cx >> 15) as i16, (cy >> 15) as i16)]);
        let mut crates = Crates::from_map(&map);
        assert_eq!(
            crates.hit_vehicle(i64::from(cx), i64::from(cy), 64, 12, 6, 3),
            0
        );
        assert_eq!(
            crates.hit_vehicle(i64::from(cx) + (200 << 16), i64::from(cy), 64, 12, 6, 2),
            0
        );
        assert!(crates.c[0].intact());
    }
}
