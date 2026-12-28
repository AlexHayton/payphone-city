//! Street barricades placed by the map that vehicles can crash through.
//!
//! Map startup objects with `remap < 128` and `kind == OBJ_BARRICADE` (`6`)
//! or `OBJ_BARRICADE_ALT` (`24`) are owned by [`Barricades`] instead of the
//! static sprite batch so moving vehicles can crash through them and send them
//! tumbling.

use crate::cars;
use crate::hash::{SimHash, StateHasher};
use crate::map::{SimMap, ground};
use ppc_fixed::trig::{cos, dir16, sin};
use ppc_formats::cmp::StartupObject;

/// Style object index for a road barricade (`STYLE001`–`003` object `0x06`).
pub const OBJ_BARRICADE: u8 = 6;
/// Alternate style object index sharing the barricade sprite (`0x18`).
pub const OBJ_BARRICADE_ALT: u8 = 24;

/// [`Barricade::kind`] of a police roadblock's barrier: drawn as
/// [`OBJ_BARRICADE_ALT`], gone with the roadblock.
pub const ROADBLOCK: u8 = 0x80 | OBJ_BARRICADE_ALT;

/// Barricade half-thickness in sim pixels (`32×16` original px = `16×8` sim px).
pub const BARRICADE_MARGIN: i32 = 4;
/// Offset along the barricade's long axis for the end test points (sim px).
const SPAN_HALF: i64 = 6;

/// Tumble animation length in 50 Hz ticks when crashed.
pub const BARRICADE_ANIM_TICKS: i32 = 12;
const BARRICADE_FRAME_TICKS: i32 = 3;
/// Maximum knock speed per tick in 16.16 sim pixels.
const MAX_KNOCK_SPEED: i64 = 4 << 16;
/// Snap tiny sliding velocities to zero below this threshold.
const REST_VEL: i64 = 4096;

/// Whether a map startup object is a crashable barricade owned by the simulation.
pub fn is_barricade(o: &StartupObject) -> bool {
    o.remap < 128 && matches!(o.kind, OBJ_BARRICADE | OBJ_BARRICADE_ALT)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Barricade {
    /// Position in 16.16 sim pixels.
    pub x: i64,
    pub y: i64,
    pub layer: i32,
    /// Original startup object kind (`6` or `24`).
    pub kind: u8,
    /// Heading in 0..256 steps (0 = north, clockwise).
    pub angle: i32,
    /// Sliding velocity in 16.16 sim pixels per tick.
    pub vx: i64,
    pub vy: i64,
    pub crashed: bool,
    /// Remaining tumble animation ticks while crashing.
    pub anim: i32,
}

impl Barricade {
    /// The style object it is drawn as.
    pub fn object(self) -> usize {
        usize::from(self.kind & 0x7f)
    }

    /// A roadblock's barrier, still standing?
    pub fn blocks(&self) -> bool {
        self.kind == ROADBLOCK && !self.crashed
    }

    /// Sprite frame within [`OBJ_BARRICADE`]: `0` upright, `8..=11` tumbling,
    /// settling on `9` (lying flat on its side).
    pub fn frame(self) -> usize {
        if !self.crashed {
            return 0;
        }
        if self.anim > 0 {
            let elapsed = (BARRICADE_ANIM_TICKS - self.anim).max(0);
            8 + ((elapsed / BARRICADE_FRAME_TICKS) as usize % 4)
        } else {
            9
        }
    }
}

impl SimHash for Barricade {
    fn sim_hash(&self, h: &mut StateHasher) {
        h.bytes(&self.x.to_le_bytes());
        h.bytes(&self.y.to_le_bytes());
        h.i32(self.layer);
        h.u8(self.kind);
        h.i32(self.angle);
        h.bytes(&self.vx.to_le_bytes());
        h.bytes(&self.vy.to_le_bytes());
        h.bool(self.crashed);
        h.i32(self.anim);
    }
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Barricades {
    pub b: Vec<Barricade>,
    pub stat_crashed: u64,
}

impl Barricades {
    pub fn new() -> Self {
        Self::default()
    }

    /// Extract all barricades from the map's startup objects.
    pub fn from_map(map: &SimMap) -> Self {
        let b = map
            .cmp()
            .objects
            .iter()
            .filter(|o| is_barricade(o))
            .map(|o| {
                let height = 6 * 64 - 1 - i32::from(o.z);
                Barricade {
                    x: i64::from(o.x) << 15,
                    y: i64::from(o.y) << 15,
                    layer: (height >> 6).clamp(0, 5),
                    kind: o.kind,
                    angle: crate::cars::angle_from_1024(i32::from(o.rotation)),
                    vx: 0,
                    vy: 0,
                    crashed: false,
                    anim: 0,
                }
            })
            .collect();
        Self { b, stat_crashed: 0 }
    }

    /// Put up a police roadblock's barrier across a road running along `axis`.
    pub fn put_up(&mut self, x: i64, y: i64, layer: i32, axis: i32) {
        self.b.push(Barricade {
            x,
            y,
            layer,
            kind: ROADBLOCK,
            angle: axis,
            ..Barricade::default()
        });
    }

    /// Roadblock barriers still standing.
    pub fn standing(&self) -> usize {
        self.b.iter().filter(|b| b.blocks()).count()
    }

    /// Advance sliding barricades and tumble animations by one 50 Hz tick.
    pub fn tick(&mut self, map: &SimMap) {
        for bar in &mut self.b {
            if bar.anim > 0 {
                bar.anim -= 1;
            }
            if bar.vx == 0 && bar.vy == 0 {
                continue;
            }
            let nx = bar.x + bar.vx;
            let ny = bar.y + bar.vy;
            let (bx, by) = ((nx >> 21) as i32, (ny >> 21) as i32);
            let blocked = !ground::walkable(map.nav_ground(bx, by, bar.layer))
                || map.wall_cross(bar.layer, bar.x as i32, bar.y as i32, nx as i32, ny as i32)
                || map.trunk_hit_box(bar.layer, nx as i32, ny as i32, BARRICADE_MARGIN);
            if blocked {
                bar.vx = 0;
                bar.vy = 0;
            } else {
                bar.x = nx;
                bar.y = ny;
            }
            bar.vx = (bar.vx * 7) / 8;
            bar.vy = (bar.vy * 7) / 8;
            if bar.vx.abs() < REST_VEL {
                bar.vx = 0;
            }
            if bar.vy.abs() < REST_VEL {
                bar.vy = 0;
            }
        }
    }

    /// Test a moving vehicle's oriented bounding box against barricades on `layer`.
    /// Returns the number of newly crashed barricades.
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
        let reach = i64::from(hl.max(hw) + BARRICADE_MARGIN + SPAN_HALF as i32 + 4) << 16;
        let mut newly_crashed = 0;
        for bar in &mut self.b {
            if bar.layer != layer {
                continue;
            }
            if (bar.x - cx).abs() > reach || (bar.y - cy).abs() > reach {
                continue;
            }
            // Test centre and both ends along the barricade's long axis.
            let (rx, ry) = (i64::from(cos(bar.angle)), i64::from(sin(bar.angle)));
            let hit = [-SPAN_HALF, 0, SPAN_HALF].into_iter().any(|off| {
                let px = bar.x + (rx * off * 4);
                let py = bar.y + (ry * off * 4);
                cars::body_hit(cx, cy, face, hl, hw, px, py, BARRICADE_MARGIN)
            });
            if !hit {
                continue;
            }
            if bar.crashed && (bar.anim > 0 || bar.vx != 0 || bar.vy != 0) {
                continue;
            }
            if !bar.crashed {
                bar.crashed = true;
                bar.anim = BARRICADE_ANIM_TICKS;
                self.stat_crashed += 1;
                newly_crashed += 1;
            } else {
                bar.anim = BARRICADE_ANIM_TICKS / 2;
            }
            let push_x = (bar.x - cx) >> 5;
            let push_y = (bar.y - cy) >> 5;
            let mut kvx = (v_vx + push_x).clamp(-MAX_KNOCK_SPEED, MAX_KNOCK_SPEED);
            let mut kvy = (v_vy + push_y).clamp(-MAX_KNOCK_SPEED, MAX_KNOCK_SPEED);
            if kvx == 0 && kvy == 0 {
                kvx = i64::from(sin(face)) << 2;
                kvy = -i64::from(cos(face)) << 2;
            }
            bar.vx = kvx;
            bar.vy = kvy;
            bar.angle = dir16(kvx as i32, kvy as i32);
        }
        newly_crashed
    }
}

impl SimHash for Barricades {
    fn sim_hash(&self, h: &mut StateHasher) {
        h.u32(self.b.len() as u32);
        for bar in &self.b {
            bar.sim_hash(h);
        }
        h.bytes(&self.stat_crashed.to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::WallTiles;
    use ppc_fixed::fx::block_centre;
    use ppc_formats::cmp::{Block, Cmp, CmpBuilder};

    fn flat_road_map(bars: &[(i16, i16)]) -> SimMap {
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
        for &(ox, oy) in bars {
            b.object(StartupObject {
                x: ox,
                y: oy,
                z: 255,
                kind: OBJ_BARRICADE,
                remap: 0,
                rotation: 0,
                pitch: 0,
                roll: 0,
            });
        }
        // A parked car whose model happens to be 6 (remap >= 128) is not a barricade.
        b.object(StartupObject {
            x: 10 * 64,
            y: 10 * 64,
            z: 255,
            kind: OBJ_BARRICADE,
            remap: 128,
            rotation: 0,
            pitch: 0,
            roll: 0,
        });
        SimMap::new(Cmp::parse(&b.build()).unwrap(), WallTiles::NONE)
    }

    #[test]
    fn vehicle_crashes_barricade_and_it_slides_to_rest() {
        let cx = block_centre(11);
        let cy = block_centre(11);
        let map = flat_road_map(&[((cx >> 15) as i16, (cy >> 15) as i16)]);
        let mut bars = Barricades::from_map(&map);
        assert_eq!(bars.b.len(), 1);
        assert_eq!(bars.b[0].frame(), 0);
        assert!(!bars.b[0].crashed);

        let hit = bars.hit_vehicle(
            i64::from(cx),
            i64::from(cy),
            128, // south
            12,
            6,
            2,
            0,
            3 << 16,
        );
        assert_eq!(hit, 1);
        assert!(bars.b[0].crashed);
        assert_eq!(bars.stat_crashed, 1);
        assert!((8..=11).contains(&bars.b[0].frame()));

        let start_y = bars.b[0].y;
        for _ in 0..60 {
            bars.tick(&map);
        }
        assert!(bars.b[0].y > start_y, "barricade should have slid south");
        assert_eq!(bars.b[0].vx, 0);
        assert_eq!(bars.b[0].vy, 0);
        assert_eq!(bars.b[0].anim, 0);
        assert_eq!(bars.b[0].frame(), 9);
    }
}
