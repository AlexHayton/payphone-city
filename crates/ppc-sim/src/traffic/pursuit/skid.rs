//! Police cars under hard braking: the skid to a stop, the pass that ends
//! across the player's bonnet, the skidding turn after an overshoot and the
//! bump that knocks a chaser askew.
//!
//! Seen in a recording of the original (`docs/M6B_PROBES.md`, the recorded
//! chase). Distances and times are fitted to that one run, not measured.
//!
//! A skidding car has `knock` set, so the tyre marks, the street furniture
//! and the collisions treat it as any sliding car. A collision restarts
//! `knock`, which hands the car over to the ordinary slide.
use super::terrain::{Body, angle, delta};
use super::*;

/// Slower than this it brakes in a line, 16.16 px a tick.
const SKID_MIN: i64 = 3 << 15;
/// How far a skid to a stop runs, px.
const STOP_PX: i64 = 48;
const STOP_PX_MIN: i64 = 12;
/// Where it means to come to rest from a man it drives up to, px.
const BESIDE_PX: i64 = 64;
/// Furthest the tail comes round in a stop. Under 32, so that the car still
/// belongs to its lane.
const SLEW: i32 = 28;
/// The path of a skidding half turn, px, and how far the body leads it.
const TURN_PX: i64 = 104;
const TURN_LEAD: i32 = 24;
/// Ticks before a car may try another skidding turn.
const TURN_COOL: i32 = 500;
/// A pass is given up after this long.
const PASS_TICKS: i32 = 150;
/// How far ahead of him it gets before it skids across, px.
const PASS_AHEAD: i64 = 40;
/// The bump: its slide, how far round, and how long until the next one.
const ASKEW_TICKS: i32 = 24;
const ASKEW_SLEW: i32 = 20;
const ASKEW_COOL: u64 = 250;
/// What counts as driving on, and as a hard bump, 16.16 px a tick.
const DRIVING_ON: i64 = 2 << 16;
const HARD_BUMP: i64 = 1 << 16;

/// Keyed by vehicle serial, as [`Pursuits`] is.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Skids {
    slides: BTreeMap<u64, Slide>,
    passes: BTreeMap<u64, Pass>,
    /// Cars knocked askew lately, and the ticks left in which they only shove.
    bumped: BTreeMap<u64, u64>,
    /// His velocity, 16.16 px a tick, while he is wanted. His car moves
    /// every other tick, so it is the mean of the last two moves.
    pace: (i64, i64),
    last: (i64, i64),
}

/// One slide. The path starts at `dir` and curves by `curve`, the body
/// turns by `slew`, and the speed runs evenly from `from` to `to`.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
struct Slide {
    ticks: i32,
    left: i32,
    dir: i32,
    curve: i32,
    face: i32,
    slew: i32,
    /// The body swings out and back again instead of staying slewed.
    back: bool,
    from: i64,
    to: i64,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
struct Pass {
    dir: i32,
    /// The line it passes on, across its way, 16.16.
    line: i64,
    left: i32,
}

/// `(along, across)` of an offset to someone heading `dir`; right is
/// positive.
fn split(dir: i32, x: i64, y: i64) -> (i64, i64) {
    let (dx, dy) = heading_step(dir);
    let (dx, dy) = (i64::from(dx), i64::from(dy));
    (x * dx + y * dy, y * dx - x * dy)
}

fn velocity(dir: i32, speed: i64) -> (i64, i64) {
    (
        (i64::from(sin(dir)) * speed) >> 14,
        -((i64::from(cos(dir)) * speed) >> 14),
    )
}

impl Skids {
    pub(crate) fn is_empty(&self) -> bool {
        self.slides.is_empty()
            && self.passes.is_empty()
            && self.bumped.is_empty()
            && self.pace == (0, 0)
            && self.last == (0, 0)
    }

    pub(in crate::traffic) fn sim_hash(&self, h: &mut StateHasher) {
        if !self.is_empty() {
            h.bytes(b"SKD1");
            h.bytes(&bincode::serialize(self).expect("serializable skid state"));
        }
    }

    fn start(&mut self, c: &mut Car, s: Slide) {
        (c.kvx, c.kvy) = velocity(s.dir, s.from);
        c.komega = 0;
        c.knock = s.left;
        c.speed = s.from;
        c.face16 = i64::from(c.face) << FP;
        c.hold = hold::NONE;
        c.cop_wait = 0;
        c.wait = 0;
        self.passes.remove(&c.serial);
        self.slides.insert(c.serial, s);
    }

    /// A chaser running hard into the back of a man who is driving on is
    /// knocked askew and drops back, once; after that, or against a car that
    /// is coasting, it shoves (both seen in the original). `n` points from
    /// him to it. True if knocked.
    pub(in crate::traffic) fn askew(&mut self, c: &mut Car, (nx, ny): (i64, i64)) -> bool {
        if c.cop != 2 || c.hunt != 0 || c.knock > 0 || self.bumped.contains_key(&c.serial) {
            return false;
        }
        let (fx, fy) = (i64::from(sin(c.face)), -i64::from(cos(c.face)));
        let behind = nx * fx + ny * fy < 0;
        // His speed along its way.
        let pace = (self.pace.0 * fx + self.pace.1 * fy) >> 14;
        if !behind || pace <= DRIVING_ON || c.speed - pace < HARD_BUMP {
            return false;
        }
        let side = if nx * fy - ny * fx >= 0 { 1 } else { -1 };
        self.bumped.insert(c.serial, ASKEW_COOL);
        let s = Slide {
            ticks: ASKEW_TICKS,
            left: ASKEW_TICKS,
            dir: c.face,
            curve: 0,
            face: c.face,
            slew: side * ASKEW_SLEW,
            back: true,
            from: pace * 3 / 4,
            to: pace / 3,
        };
        self.start(c, s);
        true
    }
}

impl Traffic {
    /// Once a tick, before the cars drive: his velocity, and the slides and
    /// passes that are over.
    pub(in crate::traffic) fn prune_skids(&mut self) {
        if self.wanted == 0 || !self.pl_active {
            self.skids = Skids::default();
            return;
        }
        let last = self.skids.last;
        self.skids.pace = ((self.pl_vx + last.0) / 2, (self.pl_vy + last.1) / 2);
        self.skids.last = (self.pl_vx, self.pl_vy);
        let cars = &self.cars[..self.n];
        let chasing = |id: u64| {
            cars.iter()
                .find(|c| c.serial == id && c.cop == 2 && !c.done && !c.wrecked && !c.abandoned)
        };
        self.skids
            .slides
            .retain(|id, _| chasing(*id).is_some_and(|c| c.knock > 0));
        self.skids
            .passes
            .retain(|id, _| chasing(*id).is_some_and(|c| c.knock == 0));
        self.skids.bumped.retain(|id, left| {
            *left = left.saturating_sub(1);
            *left > 0 && chasing(*id).is_some()
        });
    }

    /// One tick of car `idx`'s own slide; false if it has none, or if a
    /// collision has taken it over.
    pub(in crate::traffic) fn skid_step(
        &mut self,
        map: &SimMap,
        cars: &[CarInfo],
        idx: usize,
    ) -> bool {
        let id = self.cars[idx].serial;
        let Some(&(mut s)) = self.skids.slides.get(&id) else {
            return false;
        };
        if self.cars[idx].knock != s.left {
            self.skids.slides.remove(&id);
            return false;
        }
        s.left -= 1;
        let done = s.ticks - s.left;
        let c = &self.cars[idx];
        let speed = s.from + (s.to - s.from) * i64::from(done) / i64::from(s.ticks);
        let dir = (s.dir + s.curve * done / s.ticks) & 255;
        let face = if s.back {
            s.face + s.slew * 2 * done.min(s.left) / s.ticks
        } else if s.curve == 0 {
            s.face + s.slew * done / s.ticks
        } else {
            // The body leads the path, and is square again at the end.
            let lead = done.min(s.left).min(TURN_LEAD) * s.curve.signum();
            s.face + s.curve * done / s.ticks + lead
        } & 255;
        let (vx, vy) = velocity(dir, speed);
        let to = (c.x + vx, c.y + vy);
        let (bx, by) = c.block();
        let layer = crate::vehicle::veh_layer(
            map,
            c.layer,
            bx,
            by,
            (to.0 >> BS) as i32,
            (to.1 >> BS) as i32,
            vx,
            vy,
        );
        let body = Body::new(map, &cars[c.model]);
        let clear = body.clear((c.x, c.y, c.layer), (to.0, to.1, layer), face);
        let c = &mut self.cars[idx];
        if clear {
            (c.x, c.y, c.layer) = (to.0, to.1, layer);
            c.face = face;
            c.face16 = i64::from(face) << FP;
            c.angle = face;
            (c.kvx, c.kvy) = (vx, vy);
            c.speed = speed;
            c.knock = s.left;
            if s.left > 0 {
                self.skids.slides.insert(id, s);
                return true;
            }
        }
        // Come to rest, or up against a wall.
        self.skids.slides.remove(&id);
        self.settle(map, idx, if clear { s.to } else { 0 });
        let c = &mut self.cars[idx];
        c.clear_path();
        c.want_route = true;
        c.cop_re = 0;
        true
    }

    /// Turn a car a little towards its road's direction; its new facing.
    pub(in crate::traffic) fn straighten(c: &mut Car) -> i32 {
        let off = delta(c.angle, c.face);
        if off != 0 {
            c.face = (c.face + off.clamp(-3, 3)) & 255;
            c.face16 = i64::from(c.face) << FP;
        }
        c.face
    }

    /// Does the player's car lie on the street ahead of car `idx`, further
    /// off than a skid to a stop beside him needs? Not once he has sat
    /// still: then it stops at the edge of the reach, as measured.
    pub(in crate::traffic) fn closes_in(&self, idx: usize) -> bool {
        let c = &self.cars[idx];
        if self.pl_still >= PL_STILL_TICKS || c.speed < SKID_MIN || c.turn != 0 {
            return false;
        }
        let (along, across) = split(c.angle, (self.pl_x - c.x) >> FP, (self.pl_y - c.y) >> FP);
        across.abs() <= 48 && along > BESIDE_PX + STOP_PX
    }

    /// Skid to a stop where it is, its tail swinging out so that it ends
    /// slanted across the player's way. False if it is too slow for one, or
    /// has no room.
    pub(in crate::traffic) fn skid_stop(
        &mut self,
        map: &SimMap,
        cars: &[CarInfo],
        idx: usize,
    ) -> bool {
        let c = &self.cars[idx];
        if c.speed < SKID_MIN || c.turn != 0 || c.swap != 0 || c.angle & 63 != 0 {
            return false;
        }
        let v = c.speed;
        let (along, across) = split(c.angle, (self.pl_x - c.x) >> FP, (self.pl_y - c.y) >> FP);
        let (pace, _) = split(c.angle, self.skids.pace.0, self.skids.pace.1);
        let mut run = STOP_PX;
        if along > 0 {
            // Stop short of him, counting the ground he covers meanwhile
            // if he is coming the other way.
            let coming = (-pace).max(0);
            run = run.min((along - BESIDE_PX) * v / (v + 2 * coming));
        }
        if run < STOP_PX_MIN {
            return false;
        }
        let ticks = ((run * 2) << FP) / v;
        // The nose turns to his side of the street.
        let mut slew = if across < 0 { -SLEW } else { SLEW };
        let end = |slew: i32| {
            let (dx, dy) = heading_step(c.angle);
            let to = (
                c.x + ((i64::from(dx) * run) << FP),
                c.y + ((i64::from(dy) * run) << FP),
                c.layer,
            );
            Body::new(map, &cars[c.model]).clear((c.x, c.y, c.layer), to, (c.angle + slew) & 255)
        };
        if !end(slew) {
            slew = -slew;
            if !end(slew) {
                return false;
            }
        }
        let s = Slide {
            ticks: ticks as i32,
            left: ticks as i32,
            dir: c.angle,
            curve: 0,
            face: c.face,
            slew: delta((c.angle + slew) & 255, c.face),
            back: false,
            from: v,
            to: 0,
        };
        self.skids.start(&mut self.cars[idx], s);
        true
    }

    /// Past him, and he is not coming its way: swing round in a skid, where
    /// the road is wide and empty enough.
    pub(in crate::traffic) fn skid_turn(
        &mut self,
        map: &SimMap,
        cars: &[CarInfo],
        idx: usize,
    ) -> bool {
        let c = &self.cars[idx];
        if !self.wanted_in_car
            || c.layer != self.pl_layer
            || c.uturn_cool > 0
            || c.speed < SKID_MIN
            || c.turn != 0
            || c.swap != 0
            || c.crossing
            || c.offroad
            || c.angle & 63 != 0
        {
            return false;
        }
        let (along, across) = split(c.angle, (self.pl_x - c.x) >> FP, (self.pl_y - c.y) >> FP);
        let (pace, _) = split(c.angle, self.skids.pace.0, self.skids.pace.1);
        if !(-6 * 32..=-48).contains(&along) || across.abs() > 3 * 32 || pace > 0 {
            return false;
        }
        let (bx, by) = c.block();
        let (fx, fy) = heading_step(c.angle);
        // His side first.
        let first = if across < 0 { -1 } else { 1 };
        let room = |side: i32| {
            let (sx, sy) = heading_step((c.angle + side * TURN_QUARTER) & 255);
            (0..=2).all(|k| {
                (0..=2).all(|f| {
                    let (x, y) = (bx + sx * k + fx * f, by + sy * k + fy * f);
                    roads::drivable(map, x, y, c.layer)
                        && !self.live().any(|o| {
                            o.serial != c.serial
                                && o.layer == c.layer
                                && car_on_block(cars, o, x, y)
                        })
                })
            })
        };
        let Some(side) = [first, -first].into_iter().find(|&s| room(s)) else {
            return false;
        };
        let v = c.speed;
        // From v to v / 3 the mean speed is two thirds of v.
        let ticks = (((TURN_PX * 3 / 2) << FP) / v) as i32;
        let s = Slide {
            ticks,
            left: ticks,
            dir: c.angle,
            curve: side * 128,
            face: c.face,
            slew: 0,
            back: false,
            from: v,
            to: v / 3,
        };
        let c = &mut self.cars[idx];
        c.uturn_cool = TURN_COOL;
        self.skids.start(c, s);
        self.stat_cop_uturns += 1;
        true
    }

    /// Is the lane `side` of him free from car `idx` to where it would stop?
    /// Its line across, if so.
    fn passing_line(&self, map: &SimMap, cars: &[CarInfo], idx: usize, side: i32) -> Option<i64> {
        let c = &self.cars[idx];
        let (px, py) = ((self.pl_x >> BS) as i32, (self.pl_y >> BS) as i32);
        let (fx, fy) = heading_step(c.angle);
        let (sx, sy) = heading_step((c.angle + side * TURN_QUARTER) & 255);
        let (bx, by) = c.block();
        let gap = (px - bx) * fx + (py - by) * fy;
        for k in -gap..=4 {
            let (x, y) = (px + sx + fx * k, py + sy + fy * k);
            if !roads::drivable(map, x, y, c.layer)
                || self.live().any(|o| {
                    o.serial != c.serial && o.layer == c.layer && car_on_block(cars, o, x, y)
                })
            {
                return None;
            }
        }
        Some(centre(if fx != 0 { py + sy } else { px + sx }))
    }

    /// Going past a man who has all but stopped in traffic, by the next
    /// lane, to stop across his bonnet. False if it is not passing.
    pub(in crate::traffic) fn pass_step(
        &mut self,
        map: &SimMap,
        cars: &[CarInfo],
        idx: usize,
    ) -> bool {
        let c = &self.cars[idx];
        let id = c.serial;
        if !self.skids.passes.contains_key(&id) {
            if !self.wanted_in_car
                || c.layer != self.pl_layer
                || self.pl_speed >= PL_SLOW
                || self.pl_still >= PL_STILL_TICKS
                || c.speed < SKID_MIN
                || c.turn != 0
                || c.swap != 0
                || c.crossing
                || c.offroad
                || c.angle & 63 != 0
            {
                return false;
            }
            let (along, across) = split(c.angle, (self.pl_x - c.x) >> FP, (self.pl_y - c.y) >> FP);
            let (pace, _) = split(c.angle, self.skids.pace.0, self.skids.pace.1);
            // He is going its way, however slowly, and it has room to pull out.
            if !(64..=5 * 32).contains(&along) || across.abs() > 24 || pace <= 0 {
                return false;
            }
            let near = if across < 0 { 1 } else { -1 };
            let Some(line) = [near, -near]
                .into_iter()
                .find_map(|s| self.passing_line(map, cars, idx, s))
            else {
                return false;
            };
            let pass = Pass {
                dir: c.angle,
                line,
                left: PASS_TICKS,
            };
            self.skids.passes.insert(id, pass);
        }
        let mut pass = self.skids.passes[&id];
        pass.left -= 1;
        self.skids.passes.insert(id, pass);
        let c = &self.cars[idx];
        let (along, _) = split(pass.dir, (self.pl_x - c.x) >> FP, (self.pl_y - c.y) >> FP);
        if along <= -PASS_AHEAD {
            self.skids.passes.remove(&id);
            self.rejoin(map, idx, pass.dir);
            return self.skid_stop(map, cars, idx);
        }
        // Aim well up the line; the nearer the line, the straighter.
        let (fx, fy) = heading_step(pass.dir);
        let ahead = 48i64 << FP;
        let (ax, ay) = if fx != 0 {
            (i64::from(fx) * ahead, pass.line - c.y)
        } else {
            (pass.line - c.x, i64::from(fy) * ahead)
        };
        let face = (c.face + delta(angle(ax, ay), c.face).clamp(-4, 4)) & 255;
        let speed = (c.speed + c.accel.max(ACCEL)).min(c.top);
        let (vx, vy) = velocity(face, speed);
        let to = (c.x + vx, c.y + vy, c.layer);
        let info = &cars[c.model];
        let clear = pass.left > 0
            && self.wanted_in_car
            && c.layer == self.pl_layer
            && roads::drivable(map, (to.0 >> BS) as i32, (to.1 >> BS) as i32, c.layer)
            && Body::new(map, info).clear((c.x, c.y, c.layer), to, face)
            && !self.live().any(|o| {
                o.serial != id
                    && o.layer == c.layer
                    && geom::box_hit(
                        to.0 + vx * 6,
                        to.1 + vy * 6,
                        face,
                        half_len(info),
                        half_wid(info),
                        o.x,
                        o.y,
                        o.face,
                        half_len(&cars[o.model]),
                        half_wid(&cars[o.model]),
                    )
            });
        if !clear {
            self.skids.passes.remove(&id);
            self.rejoin(map, idx, pass.dir);
            return false;
        }
        let c = &mut self.cars[idx];
        (c.x, c.y) = (to.0, to.1);
        c.face = face;
        c.face16 = i64::from(face) << FP;
        c.speed = speed;
        c.hold = hold::NONE;
        c.cop_wait = 0;
        c.wait = 0;
        true
    }

    /// Hand a passing car back to the lane under it.
    fn rejoin(&mut self, map: &SimMap, idx: usize, dir: i32) {
        let (bx, by) = self.cars[idx].block();
        self.line_from_block(map, idx, bx, by, dir);
        let c = &mut self.cars[idx];
        c.angle = dir;
        c.clear_path();
        c.want_route = true;
        c.cop_re = 0;
    }
}
