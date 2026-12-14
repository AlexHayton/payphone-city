//! Police pursuit assignments, retry budget and reverse road search.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
mod terrain;
pub(crate) mod walk;

type Tile = (i32, i32, i32);
const RETRY: u32 = 180;
const COOL: u64 = 600;

/// Keys are vehicle serials, since the fleet compacts every tick. Dropping
/// an assignment must not make the same patrol immediately eligible again.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Pursuits {
    active: BTreeMap<u64, Track>,
    resting: BTreeMap<u64, u64>,
    failed: BTreeMap<Tile, u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Track {
    origin: Tile,
    target: Tile,
    best: i32,
    stalled: u32,
    retries: u8,
    retry_at: u64,
    route: VecDeque<Tile>,
    // Progress along a detour counts even when distance increases.
    last_step: usize,
    avoid: Option<Tile>,
}

impl Pursuits {
    #[cfg(test)]
    pub(super) fn max_stall(&self) -> u32 {
        self.active.values().map(|tr| tr.stalled).max().unwrap_or(0)
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.active.is_empty() && self.resting.is_empty() && self.failed.is_empty()
    }
    pub(super) fn sim_hash(&self, h: &mut StateHasher) {
        if !self.is_empty() {
            h.bytes(b"CHS1");
            h.bytes(&bincode::serialize(self).expect("serializable pursuit state"));
        }
    }
    pub(super) fn resting(&self, id: u64) -> bool {
        self.resting.contains_key(&id)
    }
    pub(super) fn failed_near(&self, (x, y, z): Tile) -> bool {
        self.failed
            .keys()
            .any(|&(a, b, l)| l == z && (x - a).abs().max((y - b).abs()) <= 2)
    }
}

fn distance((x, y, z): Tile, (a, b, l): Tile) -> i32 {
    (a - x).abs() + (b - y).abs() + (z - l).abs() * 4
}

impl Traffic {
    pub(super) fn update_pursuits(&mut self, map: &SimMap, cars: &[CarInfo]) {
        if self.wanted == 0 || !self.pl_active {
            self.pursuits = Default::default();
            return;
        }
        let t = self.tick;
        let goal = (
            (self.pl_x >> BS) as i32,
            (self.pl_y >> BS) as i32,
            self.pl_layer,
        );
        let p = &mut self.pursuits;
        p.resting.retain(|_, until| *until > t);
        p.failed.retain(|_, until| *until > t);
        p.active.retain(|id, _| {
            self.cars[..self.n]
                .iter()
                .any(|c| c.serial == *id && c.cop == 2 && !c.done && !c.mdest_on && c.hunt == 0)
        });
        // At most one active patrol search a tick. Rotate the first candidate
        // so a blocked car cannot monopolise the search budget.
        let mut search = None;
        for offset in 0..self.n {
            let i = ((t % self.n as u64) as usize + offset) % self.n;
            let c = &mut self.cars[i];
            if c.cop != 2 || c.done || c.hunt != 0 || c.mdest_on {
                continue;
            }
            let (x, y) = c.block();
            let at = (x, y, c.layer);
            let d = distance(at, goal);
            let tr = p.active.entry(c.serial).or_insert_with(|| Track {
                origin: at,
                target: goal,
                best: d,
                retry_at: t + 8,
                ..Default::default()
            });
            let moved = distance(tr.target, goal) >= 2;
            if (!moved && d < tr.best)
                || c.cop_wait > 0
                || (c.path_i > tr.last_step && !c.path.is_empty() && c.path_i < c.path.len())
            {
                tr.best = d;
                tr.stalled = 0;
                tr.retries = 0;
            } else {
                tr.stalled = tr.stalled.saturating_add(1);
            }
            tr.last_step = c.path_i;
            if moved {
                tr.target = goal;
                tr.best = d;
                tr.avoid = None;
                if !tr.route.is_empty() {
                    tr.route.clear();
                    c.want_route = true;
                    tr.retry_at = tr.retry_at.min(t + 8);
                }
            }
            if tr.stalled >= RETRY {
                tr.stalled = 0;
                tr.retries = tr.retries.saturating_add(1);
                if tr.retries >= 3 {
                    p.failed.insert(tr.origin, t + COOL);
                    p.resting.insert(c.serial, t + COOL);
                    p.active.remove(&c.serial);
                    c.cop = 1;
                    c.cop_wait = 0;
                    c.clear_path();
                    c.want_route = true;
                    c.top = (i64::from(cars[c.model].max_speed) * STYLE_SPEED_UNIT)
                        .min(SPEED_CRUISE * SPEED_UNIT);
                    self.stat_cops_released += 1;
                    continue;
                }
                tr.avoid = tr.route.front().copied().or_else(|| {
                    c.path
                        .get(c.path_i)
                        .map(|n| (n.x.into(), n.y.into(), c.layer))
                });
                tr.route.clear();
                tr.retry_at = t;
                c.want_route = true;
            }
            if search.is_some()
                || t < tr.retry_at
                || !tr.route.is_empty()
                || c.knock > 0
                || c.cop_wait > 0
                || c.turn != 0
                || c.crossing
                || c.swap != 0
                // Leave an imminent interception to the lane controller.
                || (self.wanted_in_car && d <= COP_STOP_BLOCKS + 2 && !c.offroad && tr.retries == 0)
            {
                continue;
            }
            let remaining = c.path.len().saturating_sub(c.path_i);
            let gap = c
                .path
                .last()
                .map_or(d, |n| distance((n.x.into(), n.y.into(), c.layer), goal));
            // Preserve normal lane following where it gives a good approach.
            if tr.retries > 0 || c.offroad || gap > COP_NEAR_FOOT || remaining > d as usize + 5 {
                search = Some(i);
                tr.retry_at = t + 60;
            }
        }
        if let Some(i) = search {
            self.plan_terrain(map, cars, i, goal);
        }
    }
}

fn centre(v: i32) -> i64 {
    i64::from(v * 32 + 16) << FP
}

impl Car {
    pub(super) fn has_foot_approach(&self, in_car: bool, px: i32, py: i32, layer: i32) -> bool {
        self.cop == 2
            && !in_car
            && self.layer == layer
            && (self.cop_dest_x, self.cop_dest_y) == (px, py)
            && self.path_i < self.path.len()
            && self.path.last().is_some_and(|end| {
                (i32::from(end.x) - px)
                    .abs()
                    .max((i32::from(end.y) - py).abs())
                    <= COP_NEAR_FOOT
            })
    }
}

impl Traffic {
    // Check the short walk from the road centre to the player's actual position.
    // Thin walls and unsupported ground can separate two otherwise nearby tiles.
    pub(super) fn clear_approach(&self, map: &SimMap, bx: i32, by: i32) -> bool {
        walk::waypoint(
            map,
            self.pl_layer,
            (centre(bx), centre(by)),
            (self.pl_x, self.pl_y),
        )
        .is_some()
    }

    pub(super) fn road_reinforcement(
        &mut self,
        map: &SimMap,
        cars: &[CarInfo],
        station: Option<(i32, i32)>,
    ) -> Option<usize> {
        let (px, py, z) = (
            (self.pl_x >> BS) as i32,
            (self.pl_y >> BS) as i32,
            self.pl_layer,
        );
        // One reverse breadth-first search per dispatch. A visited cell has a
        // legal first heading towards a stop, even on a one-way street. Keep
        // different elevations separate, unlike the mission route field.
        let length = world_len(cars.iter().find(|c| c.model == COP_MODEL)?);
        let mut field = Box::new([0xff; 65536]);
        let mut queue = VecDeque::new();
        let mut stops = Vec::new();
        for dy in -COP_NEAR_FOOT..=COP_NEAR_FOOT {
            for dx in -COP_NEAR_FOOT..=COP_NEAR_FOOT {
                let (x, y) = (px + dx, py + dy);
                if roads::drivable(map, x, y, z) && self.clear_approach(map, x, y) {
                    stops.push((dx.abs() + dy.abs(), x, y));
                }
            }
        }
        stops.sort_unstable();
        for (_, x, y) in stops {
            field[(y * 256 + x) as usize] = 4;
            queue.push_back((x, y, 0));
        }
        let ring = self.view_blocks + 6;
        let mut candidates = Vec::new();
        while let Some((x, y, dist)) = queue.pop_front() {
            if dist == route::MAX {
                continue;
            }
            // Direction indices use route::field_follow's N, S, W, E order.
            for (dir, angle) in [0, 128, 192, 64].into_iter().enumerate() {
                let (dx, dy) = heading_step(angle);
                let (sx, sy) = (x - dx, y - dy);
                if !(0..256).contains(&sx) || !(0..256).contains(&sy) {
                    continue;
                }
                let next = &mut field[(sy * 256 + sx) as usize];
                if *next != 0xff
                    || !roads::fits(map, sx, sy, z, angle & 127, length)
                    || !roads::dir_allowed(map, sx, sy, z, angle)
                    || !roads::fits_entering(map, x, y, z, angle, length)
                    || roads::nav_step_layer(map, sx, sy, z, angle) != Some(z)
                    || map.wall_cross(
                        z,
                        (sx * 32 + 16) << FP,
                        (sy * 32 + 16) << FP,
                        (x * 32 + 16) << FP,
                        (y * 32 + 16) << FP,
                    )
                {
                    continue;
                }
                *next = dir as u8;
                queue.push_back((sx, sy, dist + 1));
                if self.in_view(sx, sy) || self.pursuits.failed_near((sx, sy, z)) {
                    continue;
                }
                let near_station =
                    station.is_some_and(|(a, b)| (sx - a).abs().max((sy - b).abs()) <= 6);
                let radius = (sx - px).abs().max((sy - py).abs());
                if near_station || (radius <= ring && !self.is_junction(sx, sy, z)) {
                    // Prefer the normal ring, then try closer off-screen roads
                    // if the reachable network stops short of the ring.
                    let priority = if near_station {
                        0
                    } else if radius == ring {
                        1
                    } else {
                        2
                    };
                    candidates.push((priority, dist, sx, sy, angle));
                }
            }
        }
        // Keep station priority. Break ties deterministically without consuming
        // a random number per rejected spawn point.
        candidates.sort_unstable();
        for (_, _, x, y, angle) in candidates {
            if let Some(idx) = self.cop_place(map, cars, x, y, z, angle, 2) {
                let c = &mut self.cars[idx];
                let mut path = [Node::default(); route::MAX];
                let n = route::field_follow(&field, x, y, &mut path);
                c.path.extend_from_slice(&path[..n]);
                let stop = path[n - 1];
                c.dest_x = i32::from(stop.x);
                c.dest_y = i32::from(stop.y);
                c.cop_dest_x = px;
                c.cop_dest_y = py;
                c.want_route = false;
                return Some(idx);
            }
        }
        None
    }
}
