//! A short pedestrian route from a possible exit to the player.
use super::*;

type Point = (i64, i64);

fn clear(map: &SimMap, z: i32, (x, y): Point, (tx, ty): Point) -> bool {
    if map.wall_cross(z, x as i32, y as i32, tx as i32, ty as i32) {
        return false;
    }
    let (dx, dy) = (tx - x, ty - y);
    // Never sample more than four world pixels apart.
    let n = 1 + (dx.abs().max(dy.abs()) >> (FP + 2));
    (0..=n).all(|i| {
        map.walkable(
            ((x + dx * i / n) >> BS) as i32,
            ((y + dy * i / n) >> BS) as i32,
            z,
        )
    })
}

// Search from the player, then follow the path back to the first visible
// waypoint. Re-evaluating the short walk lets a gate close after dismount.
pub(crate) fn waypoint(map: &SimMap, z: i32, from: Point, to: Point) -> Option<Point> {
    const R: i32 = 7;
    const W: usize = (R * 2 + 1) as usize;
    let tile = |(x, y): Point| ((x >> BS) as i32, (y >> BS) as i32);
    let (px, py) = tile(to);
    let (fx, fy) = tile(from);
    if (fx - px).abs().max((fy - py).abs()) > R {
        return None;
    }
    if clear(map, z, from, to) {
        return Some(to);
    }
    let index = |x: i32, y: i32| (y - py + R) as usize * W + (x - px + R) as usize;
    let mut seen = [false; W * W];
    let mut queue = VecDeque::from([(px, py, to, 0)]);
    seen[index(px, py)] = true;
    while let Some((x, y, point, depth)) = queue.pop_front() {
        if depth >= 12 {
            continue;
        }
        for (dx, dy) in [(0, -1), (0, 1), (-1, 0), (1, 0)] {
            let (a, b) = (x + dx, y + dy);
            if (a - px).abs().max((b - py).abs()) > R || seen[index(a, b)] || !map.walkable(a, b, z)
            {
                continue;
            }
            let next = (centre(a), centre(b));
            if !clear(map, z, point, next) {
                continue;
            }
            if (a - fx).abs().max((b - fy).abs()) <= 1 && clear(map, z, from, next) {
                return Some(if clear(map, z, from, point) {
                    point
                } else {
                    next
                });
            }
            seen[index(a, b)] = true;
            queue.push_back((a, b, next, depth + 1));
        }
    }
    None
}

impl Traffic {
    pub(in crate::traffic) fn exit_point(
        &self,
        map: &SimMap,
        cars: &[CarInfo],
        idx: usize,
    ) -> Option<Point> {
        let c = &self.cars[idx];
        let info = &cars[c.model];
        // Line up with the model's driver door. Mirror across the centre
        // line for the passenger side if that exit is obstructed.
        let width = i64::from(half_wid(info));
        let lateral = (width + 5).max(18);
        for side in [1, -1] {
            let (x, y) = crate::cars::door_pos(info, c.x, c.y, c.face, 0, side * lateral - width);
            if !clear(map, c.layer, (c.x, c.y), (x, y))
                || waypoint(map, c.layer, (x, y), (self.pl_x, self.pl_y)).is_none()
            {
                continue;
            }
            if self.live().any(|o| {
                o.serial != c.serial
                    && o.layer == c.layer
                    && box_hit(
                        x,
                        y,
                        0,
                        3,
                        3,
                        o.x,
                        o.y,
                        o.face,
                        half_len(&cars[o.model]),
                        half_wid(&cars[o.model]),
                    )
            }) {
                continue;
            }
            return Some((x, y));
        }
        None
    }
}
