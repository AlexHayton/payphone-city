//! Bounded weighted routes for a pursuit that ordinary lanes cannot serve.
//! Each edge is cardinal. Steering may cut a corner only if the whole car fits.
use super::*;
use crate::vehicle::{body_blocked, veh_layer};
use ppc_fixed::trig::dir16;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
#[cfg(test)]
mod tests;

pub(super) fn angle(x: i64, y: i64) -> i32 {
    (dir16((x >> 8) as i32, (y >> 8) as i32) >> 16) & 255
}
pub(super) fn delta(a: i32, b: i32) -> i32 {
    ((a - b + 128) & 255) - 128
}

#[derive(Clone, Copy)]
pub(super) struct Body<'a> {
    map: &'a SimMap,
    hl: i32,
    hw: i32,
}

impl<'a> Body<'a> {
    pub(super) fn new(map: &'a SimMap, info: &CarInfo) -> Self {
        Self {
            map,
            hl: half_len(info),
            hw: half_wid(info),
        }
    }

    // The same footprint test as the player vehicle. Sweep the centre as
    // well, since a thin gate can lie wholly between two samples.
    pub(super) fn clear(self, from: (i64, i64, i32), to: (i64, i64, i32), face: i32) -> bool {
        let (x, y, z) = from;
        let (tx, ty, l) = to;
        let (dx, dy) = (tx - x, ty - y);
        if self
            .map
            .wall_cross(z, x as i32, y as i32, tx as i32, ty as i32)
        {
            return false;
        }
        let steps = 1 + ((dx.abs().max(dy.abs())) >> (FP + 3));
        for i in 1..=steps {
            let (u, v) = (x + dx * i / steps, y + dy * i / steps);
            let (a, b) = ((u >> BS) as i32, (v >> BS) as i32);
            let layer = veh_layer(
                self.map,
                z,
                (x >> BS) as i32,
                (y >> BS) as i32,
                a,
                b,
                dx,
                dy,
            );
            if (i == steps && layer != l)
                || !self.map.walkable(a, b, layer)
                || body_blocked(self.map, layer, u, v, face, self.hl, self.hw)
            {
                return false;
            }
        }
        true
    }

    fn step(self, (x, y, z): Tile, dir: i32) -> Option<Tile> {
        let (dx, dy) = heading_step(dir);
        let (nx, ny) = (x + dx, y + dy);
        let l = veh_layer(
            self.map,
            z,
            x,
            y,
            nx,
            ny,
            i64::from(dx) << FP,
            i64::from(dy) << FP,
        );
        if !self.map.walkable(nx, ny, l)
            || self.map.wall_cross(
                z,
                centre(x) as i32,
                centre(y) as i32,
                centre(nx) as i32,
                centre(ny) as i32,
            )
        {
            return None;
        }
        // Check the width at the destination before adding it to the queue.
        if body_blocked(self.map, l, centre(nx), centre(ny), dir, self.hl, self.hw) {
            return None;
        }
        Some((nx, ny, l))
    }
}

fn point((x, y, z): Tile) -> (i64, i64, i32) {
    (centre(x), centre(y), z)
}

impl Traffic {
    // When the road network stops short of a useful approach, try one
    // off-screen origin per countdown. Rotate sides across failed attempts.
    pub(in crate::traffic) fn terrain_reinforcement(
        &mut self,
        map: &SimMap,
        cars: &[CarInfo],
    ) -> Option<usize> {
        let info = cars.iter().find(|c| c.model == COP_MODEL)?;
        let goal = (
            (self.pl_x >> BS) as i32,
            (self.pl_y >> BS) as i32,
            self.pl_layer,
        );
        let (px, py, z) = goal;
        let ring = self.view_blocks + 6;
        let mut starts = Vec::new();
        for side in 0..4 {
            for step in -ring..=ring {
                let (x, y) = match side {
                    0 => (px + step, py - ring),
                    1 => (px + ring, py + step),
                    2 => (px + step, py + ring),
                    _ => (px - ring, py + step),
                };
                if !roads::drivable(map, x, y, z)
                    || self.in_view(x, y)
                    || self.is_junction(x, y, z)
                    || self.pursuits.failed_near((x, y, z))
                {
                    continue;
                }
                starts.push((side, step.abs(), x, y));
            }
        }
        let turn = (self.tick / self.cop_delay() as u64) % 4;
        let (_, _, x, y) = starts
            .into_iter()
            .min_by_key(|&(s, d, ..)| ((s + turn) % 4, d))?;
        let origin = (x, y, z);
        let face = angle(self.pl_x - centre(x), self.pl_y - centre(y));
        let Some((route, _)) = self.terrain_path(Body::new(map, info), origin, face, goal, None)
        else {
            self.pursuits.failed.insert(origin, self.tick + COOL);
            return None;
        };
        let &(nx, ny, _) = route.front()?;
        let i = self.cop_place(map, cars, x, y, z, roads::step_angle(nx - x, ny - y), 2)?;
        self.cars[i].want_route = false;
        self.pursuits.active.insert(
            self.cars[i].serial,
            Track {
                origin,
                target: goal,
                best: distance(origin, goal),
                route,
                ..Default::default()
            },
        );
        Some(i)
    }

    // Positive edge costs and a fixed tie break keep the route deterministic.
    // The heuristic ignores height because a single ramp step can change it.
    fn terrain_path(
        &self,
        body: Body<'_>,
        start: Tile,
        face: i32,
        goal: Tile,
        avoid: Option<Tile>,
    ) -> Option<(VecDeque<Tile>, i32)> {
        let estimate = |(x, y, _): Tile| ((goal.0 - x).abs() + (goal.1 - y).abs() - 2).max(0) * 10;
        let mut open = BinaryHeap::from([Reverse((estimate(start), 0, start))]);
        let mut best = BTreeMap::from([(start, (0, start, face))]);
        let mut occupied = BTreeMap::new();
        for c in self.live() {
            let (x, y) = c.block();
            occupied.insert((x, y, c.layer), c.face);
        }
        for _ in 0..route::BUDGET {
            let Reverse((_, cost, at @ (x, y, z))) = open.pop()?;
            let (known, _, heading) = best[&at];
            if cost != known {
                continue;
            }
            if at != start
                && z == goal.2
                && (goal.0 - x).abs() + (goal.1 - y).abs() <= 2
                && (self.wanted_in_car || self.clear_approach(body.map, x, y))
            {
                let mut route = VecDeque::new();
                let mut pos = at;
                while pos != start {
                    let (_, prev, dir) = best[&pos];
                    if !body.clear(point(prev), point(pos), dir) {
                        return None;
                    }
                    route.push_front(pos);
                    pos = prev;
                }
                return Some((route, cost));
            }
            for dir in [0, 64, 128, 192] {
                if delta(dir, heading).abs() > 64 {
                    continue;
                }
                let Some(next) = body.step(at, dir) else {
                    continue;
                };
                let mut price = if roads::drivable(body.map, x, y, z) {
                    if roads::dir_allowed(body.map, x, y, z, dir) {
                        10
                    } else {
                        16
                    }
                } else {
                    19
                };
                if heading != dir {
                    price += 5;
                }
                if let Some(other) = occupied.get(&next) {
                    price += if delta(*other, dir).abs() > 64 {
                        60
                    } else {
                        25
                    };
                }
                if Some(next) == avoid {
                    price += 100;
                }
                let score = cost + price;
                if best.get(&next).is_some_and(|(old, ..)| *old <= score) {
                    continue;
                }
                best.insert(next, (score, at, dir));
                open.push(Reverse((score + estimate(next), score, next)));
            }
        }
        None
    }

    pub(super) fn plan_terrain(&mut self, map: &SimMap, cars: &[CarInfo], i: usize, goal: Tile) {
        let c = &self.cars[i];
        let (x, y) = c.block();
        let tr = &self.pursuits.active[&c.serial];
        let start = (x, y, c.layer);
        let body = Body::new(map, &cars[c.model]);
        let Some((path, cost)) = self.terrain_path(body, start, c.face, goal, tr.avoid) else {
            return;
        };
        let left = c.path.len().saturating_sub(c.path_i);
        // Require a material saving before leaving a working road route.
        // A stalled or partial route does not count as a working one.
        if tr.retries == 0
            && !c.offroad
            && left > 0
            && c.path
                .last()
                .is_some_and(|n| distance((n.x.into(), n.y.into(), c.layer), goal) <= COP_NEAR_FOOT)
            && cost + 20 >= 10 * left as i32
        {
            return;
        }
        let c = &mut self.cars[i];
        self.pursuits.active.get_mut(&c.serial).unwrap().route = path;
        c.clear_path();
        c.want_route = false;
        c.lane_set = false;
        c.wait = 0;
        c.reverse = 0;
    }

    pub(in crate::traffic) fn drive_pursuit(
        &mut self,
        map: &SimMap,
        cars: &[CarInfo],
        idx: usize,
    ) -> bool {
        let (left, right) = self.cars[..self.n].split_at_mut(idx);
        let (c, rest) = right.split_first_mut().unwrap();
        let Some(tr) = self.pursuits.active.get_mut(&c.serial) else {
            return false;
        };
        if tr.route.is_empty() {
            // Once off the lane network do not let the lane follower drive
            // through a closed gate while waiting for the next search.
            if c.offroad && self.tick < tr.retry_at {
                c.speed = (c.speed - c.brake.max(BRAKE)).max(0);
                return true;
            }
            return false;
        }
        c.want_route = false;
        c.cop_wait = 0;
        let here = (c.x, c.y, c.layer);
        let body = Body::new(map, &cars[c.model]);
        while let Some(&tile) = tr.route.front() {
            let (x, y, z) = point(tile);
            if c.layer != z || (x - c.x).abs().max((y - c.y).abs()) > 10 << FP {
                break;
            }
            tr.route.pop_front();
            tr.stalled = 0;
        }
        // Look through the next bend only with a clear swept shortcut.
        let mut aim = None;
        for n in (0..tr.route.len().min(3)).rev() {
            let tile = tr.route[n];
            let (x, y, z) = point(tile);
            let dir = angle(x - c.x, y - c.y);
            if n > 0 && (z != c.layer || tr.route.iter().take(n).any(|p| p.2 != z)) {
                continue;
            }
            // Smoothing a turn should not cut through the vehicle that the
            // planner chose to pass. The ordinary contact solver stays active.
            if n > 0
                && left.iter().chain(rest.iter()).any(|other| {
                    if other.done
                        || other.layer != c.layer
                        || (other.x - c.x).abs().max((other.y - c.y).abs()) > 6 << BS
                    {
                        return false;
                    }
                    let info = &cars[other.model];
                    geom::sweep_toi(
                        c.x,
                        c.y,
                        dir,
                        body.hl,
                        body.hw,
                        other.x,
                        other.y,
                        other.face,
                        half_len(info),
                        half_wid(info),
                        (x - c.x) / 32,
                        (y - c.y) / 32,
                        32,
                    ) >= 0
                })
            {
                continue;
            }
            if delta(dir, c.face).abs() <= 76 && body.clear(here, (x, y, z), dir) {
                aim = Some((n, dir));
                break;
            }
        }
        if let Some((n, dir)) = aim {
            let turn = delta(dir, c.face);
            let cap = if turn.abs() > 24 {
                SPEED_TURN_TIGHT * SPEED_UNIT
            } else {
                c.top
            };
            let speed = if c.speed > cap {
                (c.speed - c.brake.max(BRAKE)).max(cap)
            } else {
                (c.speed + c.accel.max(ACCEL)).min(cap)
            };
            let yaw = (2 + (speed >> 16) as i32).min(6);
            let face = (c.face + turn.clamp(-yaw, yaw)) & 255;
            let dx = (i64::from(sin(face)) * speed) >> 14;
            let dy = -(i64::from(cos(face)) * speed) >> 14;
            let (x, y) = (c.x + dx, c.y + dy);
            let (bx, by) = c.block();
            let z = veh_layer(
                map,
                c.layer,
                bx,
                by,
                (x >> BS) as i32,
                (y >> BS) as i32,
                dx,
                dy,
            );
            if body.clear(here, (x, y, z), face) {
                tr.route.drain(..n);
                c.x = x;
                c.y = y;
                c.layer = z;
                c.face = face;
                c.face16 = i64::from(face) << FP;
                c.angle = (face + 32) & 192;
                c.speed = speed;
                c.hold = hold::NONE;
                return true;
            }
        }
        // The gate closed or we overshot a turn. Leave room for the normal
        // road controller to recover before trying another shortcut.
        tr.avoid = tr.route.front().copied();
        tr.route.clear();
        tr.retry_at = self.tick + 20;
        c.want_route = true;
        c.speed = (c.speed - c.brake.max(BRAKE)).max(0);
        let (bx, by) = c.block();
        let dir = c.angle;
        self.line_from_block(map, idx, bx, by, dir);
        true
    }
}
