use ppc_render::glam::Vec2;
use std::collections::HashMap;

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub enum Caster {
    Parked([i32; 3]),
    Traffic(u64),
    Driven,
    Player,
    Ped(usize),
}

#[derive(Default)]
pub struct History {
    samples: HashMap<Caster, (Vec2, Vec2, bool)>,
    time: f64,
    alpha: f32,
}

impl History {
    pub fn begin(&mut self, seconds: f64) {
        self.samples.retain(|_, (_, _, seen)| std::mem::take(seen));
        let dt = (seconds - self.time).max(0.0) as f32;
        self.alpha = 1.0 - (-dt / 0.1).exp();
        self.time = seconds;
    }

    pub fn smooth(&mut self, id: Caster, pos: [f32; 3], target: [f32; 2]) -> [f32; 2] {
        let xy = Vec2::new(pos[0], pos[1]);
        let mut offset = Vec2::from(target);
        // Ignore stale positions after teleports or reuse of a crowd slot.
        if let Some(&(prev, old, _)) = self.samples.get(&id)
            && prev.distance_squared(xy) < 64.0 * 64.0
        {
            offset = old.lerp(offset, self.alpha);
        }
        self.samples.insert(id, (xy, offset, true));
        offset.to_array()
    }
}

pub fn blend(
    pos: [f32; 3],
    height: f32,
    sun: [f32; 2],
    night: f32,
    lamps: &[[f32; 2]],
    beams: &[([f32; 2], [f32; 2])],
) -> [f32; 2] {
    let xy = Vec2::new(pos[0], pos[1]);
    let mut first = (0.0, Vec2::ZERO);
    let mut second = first;
    let mut consider = |strength: f32, offset: Vec2| {
        if strength > first.0 {
            second = first;
            first = (strength, offset);
        } else if strength > second.0 {
            second = (strength, offset);
        }
    };
    for &lamp in lamps {
        let delta = xy - Vec2::from(lamp);
        let d2 = delta.length_squared();
        if d2 < 165.0 * 165.0 {
            let d = d2.sqrt();
            // Linear near the pole so the offset passes through zero.
            let offset = (delta * (height / 44.0)).clamp_length_max((height * 1.85).min(12.0));
            consider(1.35 * (1.0 - d / 165.0), offset);
        }
    }
    for &(origin, forward) in beams {
        let delta = xy - Vec2::from(origin);
        let d2 = delta.length_squared();
        if !(24.0 * 24.0..145.0 * 145.0).contains(&d2) {
            continue;
        }
        let d = d2.sqrt();
        let dir = delta / d;
        let cone = (dir.dot(Vec2::from(forward)) - 0.68) / 0.32;
        // Ease in beyond the self-light exclusion radius.
        let strength = 1.4 * (1.0 - d / 145.0) * cone * ((d - 24.0) / 12.0).min(1.0);
        consider(strength, dir * (height * 1.65).min(13.0));
    }
    if first.0 == 0.0 {
        return sun;
    }
    // Square relative strengths, keeping the ambient fade independent of the runner-up.
    let ratio = second.0 / first.0;
    let local = (first.1 + second.1 * (ratio * ratio)) / (1.0 + (ratio * ratio));
    Vec2::from(sun)
        .lerp(local, (night * first.0).min(1.0))
        .to_array()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opposing_lamps_cross_smoothly() {
        let lamps = [[-40.0, 0.0], [40.0, 0.0]];
        let offset = |x| blend([x, 0.0, 0.0], 7.0, [8.0, 0.0], 1.0, &lamps, &[])[0];
        assert_eq!(offset(0.0), 0.0);
        assert!((offset(0.1) - offset(-0.1)).abs() < 0.05);
        assert_eq!(
            blend([0.0; 3], 7.0, [8.0; 2], 1.0, &[[0.0; 2]], &[]),
            [0.0; 2]
        );
    }

    #[test]
    fn headlights_compete_by_strength_and_only_two_sources_count() {
        let a = ([-36.0, 0.0], [1.0, 0.0]);
        let b = ([0.0, -60.0], [0.0, 1.0]);
        let weak = ([130.0, 0.0], [-1.0, 0.0]);
        let sample =
            |beams: &[([f32; 2], [f32; 2])]| blend([0.0; 3], 7.0, [0.0; 2], 1.0, &[], beams);
        let [x, y] = sample(&[a, b]);
        assert!(x > y && y > 0.0);
        assert!((x / y - (109.0_f32 / 85.0).powi(2)).abs() < 0.001);
        assert_eq!(sample(&[weak, b, a]), [x, y]);
        let lamp = [[0.0, -30.0]];
        assert_eq!(
            blend(
                [0.0; 3],
                7.0,
                [0.0; 2],
                1.0,
                &lamp,
                &[([24.0, 0.0], [-1.0, 0.0])]
            ),
            blend([0.0; 3], 7.0, [0.0; 2], 1.0, &lamp, &[])
        );
    }

    #[test]
    fn smoothing_uses_elapsed_time_and_forgets_missing_entities() {
        for steps in [3, 6, 12] {
            let mut h = History::default();
            let id = Caster::Traffic(7);
            h.begin(0.0);
            h.smooth(id, [0.0; 3], [1.0; 2]);
            for i in 1..=steps {
                h.begin(0.1 * i as f64 / steps as f64);
                h.smooth(id, [0.0; 3], [0.0; 2]);
            }
            assert!((h.samples[&id].1.x - (-1.0_f32).exp()).abs() < 0.00001);
            h.begin(0.11);
            h.begin(0.12);
            assert_eq!(h.smooth(id, [0.0; 3], [2.0; 2]), [2.0; 2]);
        }
    }
}
