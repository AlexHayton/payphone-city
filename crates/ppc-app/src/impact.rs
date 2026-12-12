use ppc_sim::audio::{AudioEvent, snd};
use ppc_sim::marks;
use ppc_sim::ppc_fixed::trig::{cos, dir16, sin};
use ppc_sim::world::World;

const MAX_PARTICLES: usize = 128;
const BLOOD_COUNT: usize = 4;
const SPARK_COUNT: usize = 3;
const SPARK_LIFE: i32 = 8;
const DEBRIS_COUNT: usize = 4;
const GRAVITY: i64 = 8_000;
const FP: i64 = 1 << 16;
const LOW_COLLISION_HEIGHT: i64 = 8 * FP;
const MAX_IMPACT_SPEED: i64 = 8 * FP;
const BULLET_IMPACT_SPEED: i64 = 4 * FP;
const PUNCH_IMPACT_SPEED: i64 = FP / 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Blood,
    Spark,
    Debris,
}

#[derive(Debug, Clone, Copy)]
struct Particle {
    x: i64,
    y: i64,
    height: i64,
    prev_x: i64,
    prev_y: i64,
    prev_height: i64,
    vx: i64,
    vy: i64,
    vz: i64,
    layer: i32,
    life: i32,
    age: i32,
    kind: Kind,
    frame: usize,
    angle: i32,
    bounces: u8,
}

#[derive(Debug, Clone, Copy)]
struct PedState {
    serial: u64,
    alive: bool,
    x: i64,
    y: i64,
    shot: i32,
    fall: i32,
    down: i32,
    corpse: bool,
}

#[derive(Debug, Clone, Copy)]
struct VehicleState {
    x: i64,
    y: i64,
    layer: i32,
    face: i32,
    half_len: i32,
    half_wid: i32,
    vx: i64,
    vy: i64,
}

pub(crate) struct ImpactSnapshot {
    peds: Vec<PedState>,
    smashes: [i32; ppc_sim::pickups::MAX_SMASHES],
    vehicles: Vec<VehicleState>,
    player_pos: (i64, i64),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ImpactSprite {
    pub x: i32,
    pub y: i32,
    pub height: i32,
    pub layer: i32,
    pub object: usize,
    pub frame: usize,
    pub angle: i32,
    pub spark: bool,
}

pub(crate) struct ImpactParticles {
    particles: Vec<Particle>,
    rng: u32,
    ped_vehicle_contacts: Vec<u64>,
}

impl ImpactParticles {
    pub(crate) fn new() -> Self {
        Self {
            particles: Vec::with_capacity(MAX_PARTICLES),
            rng: 0x71C3_4A29,
            ped_vehicle_contacts: Vec::new(),
        }
    }

    pub(crate) fn snapshot(world: &World) -> ImpactSnapshot {
        ImpactSnapshot {
            peds: world
                .peds
                .p
                .iter()
                .map(|p| PedState {
                    serial: p.serial,
                    alive: p.alive,
                    x: p.x,
                    y: p.y,
                    shot: p.shot,
                    fall: p.fall,
                    down: p.down,
                    corpse: p.corpse,
                })
                .collect(),
            smashes: world.pickups.smashes.map(|s| s.left),
            vehicles: vehicle_states(world),
            player_pos: (i64::from(world.player.x), i64::from(world.player.y)),
        }
    }

    pub(crate) fn after_tick(
        &mut self,
        world: &World,
        before: &ImpactSnapshot,
        audio: &[AudioEvent],
    ) {
        let vehicles = vehicle_states(world);
        let mut ped_vehicle_contacts = Vec::new();
        for (i, p) in world.peds.p.iter().enumerate() {
            let Some(was) = before.peds.get(i) else {
                continue;
            };
            if !was.alive || p.serial != was.serial {
                continue;
            }
            let vehicle_contact = vehicle_velocity_at_ped(&vehicles, p.x, p.y, p.layer);
            let moving_vehicle_contact = vehicle_contact.filter(|(vx, vy)| *vx != 0 || *vy != 0);
            if p.alive && !p.corpse && moving_vehicle_contact.is_some() {
                ped_vehicle_contacts.push(p.serial);
            }

            let shot_hit = p.shot != 0 && (was.shot == 0 || !was.corpse && p.corpse);
            let punch_hit = (was.fall == 0 && p.fall > 0) || (was.down == 0 && p.down > 0);
            let vehicle_hit = p.alive
                && !p.corpse
                && !self.ped_vehicle_contacts.contains(&p.serial)
                && moving_vehicle_contact.is_some();
            if shot_hit || punch_hit || (!was.corpse && p.corpse) || vehicle_hit {
                let player_velocity = (
                    i64::from(world.player.x) - before.player_pos.0,
                    i64::from(world.player.y) - before.player_pos.1,
                );
                let (heading, velocity) = if shot_hit {
                    (
                        p.shot_dir,
                        velocity_from_heading(p.shot_dir, BULLET_IMPACT_SPEED),
                    )
                } else if punch_hit {
                    let heading = (p.angle + 128) & 255;
                    (heading, velocity_from_heading(heading, PUNCH_IMPACT_SPEED))
                } else if let Some((vx, vy)) = moving_vehicle_contact {
                    (heading_from_velocity(vx, vy), (vx, vy))
                } else {
                    let velocity = if player_velocity != (0, 0) {
                        player_velocity
                    } else {
                        (p.x - was.x, p.y - was.y)
                    };
                    (heading_from_velocity(velocity.0, velocity.1), velocity)
                };
                self.burst(p.x, p.y, p.layer, Kind::Blood, heading, velocity);
            }
        }
        self.ped_vehicle_contacts = ped_vehicle_contacts;

        for (i, smash) in world.pickups.smashes.iter().enumerate() {
            if smash.left > before.smashes[i] {
                let (vx, vy) = nearest_vehicle_velocity(before, smash.x, smash.y, smash.layer)
                    .unwrap_or((0, 0));
                self.burst(
                    smash.x,
                    smash.y,
                    smash.layer,
                    Kind::Debris,
                    heading_from_velocity(vx, vy),
                    (vx, vy),
                );
            }
        }

        for event in audio {
            let AudioEvent::Sfx { id, x, y, layer } = *event else {
                continue;
            };
            if matches!(
                id,
                snd::IMPACT_LIGHT | snd::IMPACT_MED | snd::IMPACT_HARD | snd::CRASH | snd::WALL
            ) {
                let (vx, vy) = nearest_vehicle_velocity(before, i64::from(x), i64::from(y), layer)
                    .unwrap_or((0, 0));
                self.burst(
                    i64::from(x),
                    i64::from(y),
                    layer,
                    Kind::Spark,
                    heading_from_velocity(vx, vy),
                    (vx, vy),
                );
            }
        }

        self.tick(world);
    }

    pub(crate) fn sprites(&self, alpha: f32) -> Vec<ImpactSprite> {
        self.particles
            .iter()
            .map(|p| {
                let blend = |a: i64, b: i64| (a as f64 + (b - a) as f64 * f64::from(alpha)) as i32;
                let (object, frame, spark) = match p.kind {
                    Kind::Blood => (marks::OBJ_BLOODY, (p.age / 3).clamp(0, 3) as usize, false),
                    Kind::Spark => (marks::OBJ_SPARK, 0, true),
                    Kind::Debris => (marks::OBJ_LUMP, p.frame, false),
                };
                ImpactSprite {
                    x: blend(p.prev_x, p.x),
                    y: blend(p.prev_y, p.y),
                    height: blend(p.prev_height, p.height),
                    layer: p.layer,
                    object,
                    frame,
                    angle: p.angle,
                    spark,
                }
            })
            .collect()
    }

    fn burst(
        &mut self,
        x: i64,
        y: i64,
        layer: i32,
        kind: Kind,
        heading: i32,
        impact_velocity: (i64, i64),
    ) {
        let (count, life) = match kind {
            Kind::Blood => (BLOOD_COUNT, 24),
            Kind::Spark => (SPARK_COUNT, SPARK_LIFE),
            Kind::Debris => (DEBRIS_COUNT, 42),
        };
        let impact_vx = impact_velocity.0.clamp(-MAX_IMPACT_SPEED, MAX_IMPACT_SPEED);
        let impact_vy = impact_velocity.1.clamp(-MAX_IMPACT_SPEED, MAX_IMPACT_SPEED);
        let impact_speed = impact_vx.abs().max(impact_vy.abs());
        for _ in 0..count {
            if self.particles.len() == MAX_PARTICLES {
                self.particles.remove(0);
            }
            let r = self.random();
            let angle = (heading + ((r & 127) as i32) - 63) & 255;
            let (speed, inherit) = match kind {
                Kind::Blood => (FP / 2 + i64::from((r >> 8) & 1) * FP + impact_speed / 3, 2),
                // Sparks are a short flash at the contact point, not
                // projectiles: slow spread and little of the car's speed.
                Kind::Spark => (
                    FP / 4 + i64::from((r >> 8) & 3) * FP / 8 + impact_speed / 12,
                    6,
                ),
                Kind::Debris => (i64::from(1 + ((r >> 8) & 3)) * FP + impact_speed / 3, 2),
            };
            let (vx, vy) = (
                impact_vx / inherit + ((i64::from(sin(angle)) * speed) >> 14),
                impact_vy / inherit - ((i64::from(cos(angle)) * speed) >> 14),
            );
            let radius = if kind == Kind::Spark {
                i64::from(8 + ((r >> 20) & 15)) * FP
            } else {
                0
            };
            let (x, y) = (
                x + ((i64::from(sin(angle)) * radius) >> 14),
                y - ((i64::from(cos(angle)) * radius) >> 14),
            );
            let height = 0;
            self.particles.push(Particle {
                x,
                y,
                height,
                prev_x: x,
                prev_y: y,
                prev_height: height,
                vx,
                vy,
                vz: if kind == Kind::Spark {
                    (i64::from(1 + ((r >> 12) & 3)) * FP) / 4
                } else {
                    (i64::from(1 + ((r >> 12) & 3)) * FP) / 2 + impact_speed / 4
                },
                layer,
                life,
                age: 0,
                kind,
                frame: ((r >> 16) % 3) as usize,
                angle,
                bounces: 0,
            });
        }
    }

    fn random(&mut self) -> u32 {
        self.rng = self.rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.rng
    }

    fn tick(&mut self, world: &World) {
        for p in &mut self.particles {
            p.prev_x = p.x;
            p.prev_y = p.y;
            p.prev_height = p.height;
            p.age += 1;
            p.life -= 1;

            let (nx, ny) = (p.x + p.vx, p.y + p.vy);
            let blocked = p.height <= LOW_COLLISION_HEIGHT
                && (world
                    .map
                    .wall_cross(p.layer, p.x as i32, p.y as i32, nx as i32, ny as i32)
                    || vehicle_hit(world, p, nx, ny));
            if blocked {
                p.vx = -p.vx / 2;
                p.vy = -p.vy / 2;
            } else {
                p.x = nx;
                p.y = ny;
            }

            p.vz -= GRAVITY;
            p.height += p.vz;
            if p.height <= 0 {
                p.height = 0;
                if p.vz < -(FP / 3) && p.bounces == 0 {
                    p.vz = -p.vz / 3;
                    p.bounces = 1;
                } else {
                    p.vz = 0;
                    p.life = p.life.min(8);
                }
                p.vx = p.vx * 3 / 4;
                p.vy = p.vy * 3 / 4;
            }
        }
        self.particles.retain(|p| p.life > 0);
    }
}

fn vehicle_states(world: &World) -> Vec<VehicleState> {
    let mut vehicles = Vec::with_capacity(world.traffic.n + usize::from(world.driven.is_some()));
    if let Some(d) = &world.driven {
        vehicles.push(VehicleState {
            x: d.veh.ox,
            y: d.veh.oy,
            layer: d.layer,
            face: d.veh.angle(),
            half_len: d.veh.len / 2,
            half_wid: d.veh.wid / 2,
            vx: d.veh.vx,
            vy: d.veh.vy,
        });
    }
    vehicles.extend(world.traffic.live().map(|car| {
        let (vx, vy) = if car.knock > 0 {
            (car.kvx, car.kvy)
        } else {
            (
                (i64::from(sin(car.face)) * (car.speed >> 4)) >> 10,
                -(i64::from(cos(car.face)) * (car.speed >> 4)) >> 10,
            )
        };
        let (half_len, half_wid) = world
            .cars
            .get(car.model)
            .map_or((0, 0), ppc_sim::cars::half_size);
        VehicleState {
            x: car.x,
            y: car.y,
            layer: car.layer,
            face: car.face,
            half_len,
            half_wid,
            vx,
            vy,
        }
    }));
    vehicles
}

fn vehicle_velocity_at_ped(
    vehicles: &[VehicleState],
    x: i64,
    y: i64,
    layer: i32,
) -> Option<(i64, i64)> {
    vehicles
        .iter()
        .filter(|v| v.layer == layer)
        .filter(|v| ppc_sim::cars::body_hit(v.x, v.y, v.face, v.half_len, v.half_wid, x, y, 3))
        .min_by_key(|v| (v.x - x).abs().max((v.y - y).abs()))
        .map(|v| (v.vx, v.vy))
}

fn nearest_vehicle_velocity(
    before: &ImpactSnapshot,
    x: i64,
    y: i64,
    layer: i32,
) -> Option<(i64, i64)> {
    let max_reach = 64 * FP;
    before
        .vehicles
        .iter()
        .filter(|v| v.layer == layer)
        .filter_map(|v| {
            let distance = (v.x - x).abs().max((v.y - y).abs());
            (distance <= max_reach).then_some((distance, (v.vx, v.vy)))
        })
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, velocity)| velocity)
}

fn velocity_from_heading(heading: i32, speed: i64) -> (i64, i64) {
    (
        (i64::from(sin(heading)) * speed) >> 14,
        -(i64::from(cos(heading)) * speed) >> 14,
    )
}

fn heading_from_velocity(vx: i64, vy: i64) -> i32 {
    if vx == 0 && vy == 0 {
        0
    } else {
        (dir16((vx >> 8) as i32, (vy >> 8) as i32) >> 16) & 255
    }
}

fn vehicle_hit(world: &World, p: &Particle, x: i64, y: i64) -> bool {
    if let Some(d) = &world.driven
        && p.layer == d.layer
        && ppc_sim::cars::body_hit(
            d.veh.ox,
            d.veh.oy,
            d.veh.angle(),
            d.veh.len / 2,
            d.veh.wid / 2,
            x,
            y,
            1,
        )
    {
        return true;
    }

    world.traffic.live().any(|car| {
        if p.layer != car.layer {
            return false;
        }
        let Some(info) = world.cars.get(car.model) else {
            return false;
        };
        let (hl, hw) = ppc_sim::cars::half_size(info);
        let reach = i64::from(hl.max(hw) + 2) << 16;
        (car.x - x).abs() <= reach
            && (car.y - y).abs() <= reach
            && ppc_sim::cars::body_hit(car.x, car.y, car.face, hl, hw, x, y, 1)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ppc_formats::cmp::{Block, Cmp, CmpBuilder};
    use ppc_formats::style::CarInfo;
    use ppc_sim::map::{SimMap, WallTiles};
    use ppc_sim::traffic::Car;
    use ppc_sim::view::SimView;
    use ppc_sim::world::Start;

    fn car_info() -> CarInfo {
        CarInfo {
            width: 30,
            length: 62,
            vert: 10,
            sprite: 0,
            weight: 0,
            max_speed: 30,
            min_speed: -10,
            accel: 0,
            braking: 0,
            grip: 0,
            handling: 0,
            hls_remaps: [[0; 3]; 12],
            remap8: [0; 12],
            vtype: 4,
            model: 0,
            turning: 0,
            damagable: 1,
            value: [0; 4],
            cx: 0,
            cy: -5,
            moment: 1360,
            mass: 10 << 16,
            thrust: 15 << 16,
            tyre_adhesion_x: 9175,
            tyre_adhesion_y: 60000,
            handbrake_friction: 30000,
            footbrake_friction: 0,
            front_brake_bias: 0,
            turn_ratio: 12,
            drive_wheel_offset: -25,
            steering_wheel_offset: 25,
            back_end_slide: 0,
            handbrake_slide: 0,
            convertible: 0,
            engine: 0,
            radio: 0,
            horn: 0,
            sound_function: 0,
            fast_change: 0,
            doors: Vec::new(),
        }
    }

    fn world() -> World {
        let mut builder = CmpBuilder::new(1);
        let floor = Block {
            faces: [0, 0, 0, 0, 1],
            ..Block::default()
        };
        for x in 8..17u8 {
            for y in 8..17u8 {
                builder.set(x, y, 1, floor);
            }
        }
        World::new(
            SimMap::new(Cmp::parse(&builder.build()).unwrap(), WallTiles::NONE),
            Vec::new(),
            SimView::GAME,
            Start {
                bx: 12,
                by: 12,
                angle: None,
            },
        )
    }

    fn add_ped(world: &mut World, x: i64, y: i64) -> usize {
        let mut ped = ppc_sim::peds::Ped::default();
        ped.x = x;
        ped.y = y;
        ped.layer = 1;
        ped.alive = true;
        world.peds.p.push(ped);
        world.peds.p.len() - 1
    }

    fn add_moving_car(world: &mut World, vx: i64) {
        world.cars.push(car_info());
        world.traffic.cars[0] = Car {
            x: 12 << 21,
            y: 12 << 21,
            layer: 1,
            face: 64,
            model: 0,
            knock: 1,
            kvx: vx,
            ..Default::default()
        };
        world.traffic.n = 1;
    }

    fn average_velocity(particles: &ImpactParticles) -> i64 {
        particles
            .particles
            .iter()
            .map(|p| p.vx.abs() + p.vy.abs())
            .sum::<i64>()
            / particles.particles.len() as i64
    }

    fn wall_world() -> World {
        let mut builder = CmpBuilder::new(1);
        let floor = Block {
            faces: [0, 0, 0, 0, 1],
            ..Block::default()
        };
        for x in 8..17u8 {
            for y in 8..17u8 {
                builder.set(x, y, 1, floor);
            }
        }
        builder.set(
            13,
            12,
            1,
            Block {
                type_map: 0x80,
                faces: [46, 0, 0, 0, 1],
                ..Block::default()
            },
        );
        World::new(
            ppc_sim::map::SimMap::new(Cmp::parse(&builder.build()).unwrap(), WallTiles::gta(1)),
            Vec::new(),
            SimView::GAME,
            Start {
                bx: 12,
                by: 12,
                angle: None,
            },
        )
    }

    #[test]
    fn ped_hits_crate_smashes_and_vehicle_impacts_spawn_particles() {
        let mut world = world();
        let ped_slot = add_ped(&mut world, 12 << 16, 12 << 16);
        let before = ImpactParticles::snapshot(&world);
        world.peds.p[ped_slot].shot = 1;
        world.pickups.smashes[0] = ppc_sim::pickups::CrateSmash {
            x: 13 << 16,
            y: 12 << 16,
            layer: 1,
            left: 10,
        };
        let audio = [AudioEvent::Sfx {
            id: snd::IMPACT_HARD,
            x: 14 << 16,
            y: 12 << 16,
            layer: 1,
        }];
        let mut particles = ImpactParticles::new();
        particles.after_tick(&world, &before, &audio);
        assert_eq!(
            particles.particles.len(),
            BLOOD_COUNT + DEBRIS_COUNT + SPARK_COUNT
        );
        assert!(particles.particles.iter().any(|p| p.kind == Kind::Blood));
        assert!(particles.particles.iter().any(|p| p.kind == Kind::Debris));
        assert!(particles.particles.iter().any(|p| p.kind == Kind::Spark));
    }

    #[test]
    fn particles_are_bounded_and_expire() {
        let world = world();
        let mut particles = ImpactParticles::new();
        for _ in 0..MAX_PARTICLES {
            particles.burst(12 << 16, 12 << 16, 1, Kind::Blood, 0, (0, 0));
        }
        assert_eq!(particles.particles.len(), MAX_PARTICLES);

        let before_hash = world.hash();
        for _ in 0..40 {
            particles.tick(&world);
        }
        assert!(particles.particles.len() < MAX_PARTICLES);
        assert_eq!(world.hash(), before_hash);
    }

    #[test]
    fn particle_speed_scales_with_impact_velocity() {
        let mut punch = ImpactParticles::new();
        punch.burst(0, 0, 1, Kind::Blood, 64, (PUNCH_IMPACT_SPEED, 0));
        let mut slow_car = ImpactParticles::new();
        slow_car.burst(0, 0, 1, Kind::Blood, 64, (2 * FP, 0));
        let mut fast_car = ImpactParticles::new();
        fast_car.burst(0, 0, 1, Kind::Blood, 64, (8 * FP, 0));

        assert!(average_velocity(&slow_car) > average_velocity(&punch));
        assert!(average_velocity(&fast_car) > average_velocity(&slow_car));
    }

    #[test]
    fn car_contact_spawns_once_and_corpses_do_not_retrigger() {
        let mut slow_world = world();
        add_moving_car(&mut slow_world, 2 * FP);
        let slow_ped = add_ped(&mut slow_world, (12 << 21) + 40 * FP, 12 << 21);
        let slow_before = ImpactParticles::snapshot(&slow_world);
        slow_world.peds.p[slow_ped].x = 12 << 21;
        let mut slow_particles = ImpactParticles::new();
        slow_particles.after_tick(&slow_world, &slow_before, &[]);
        let slow_after = ImpactParticles::snapshot(&slow_world);
        slow_particles.after_tick(&slow_world, &slow_after, &[]);
        assert_eq!(slow_particles.particles.len(), BLOOD_COUNT);

        let mut fast_world = world();
        add_moving_car(&mut fast_world, 12 * FP);
        let fast_ped = add_ped(&mut fast_world, 12 << 21, 12 << 21);
        let fast_before = ImpactParticles::snapshot(&fast_world);
        fast_world.peds.p[fast_ped].corpse = true;
        let mut fast_particles = ImpactParticles::new();
        fast_particles.after_tick(&fast_world, &fast_before, &[]);
        let corpse_snapshot = ImpactParticles::snapshot(&fast_world);
        fast_particles.after_tick(&fast_world, &corpse_snapshot, &[]);
        assert_eq!(fast_particles.particles.len(), BLOOD_COUNT);
    }

    #[test]
    fn particles_bounce_off_static_walls() {
        let world = wall_world();
        let x = i64::from(13 * 32 - 1) << 16;
        let y = i64::from(12 * 32 + 16) << 16;
        assert!(
            world
                .map
                .wall_cross(1, x as i32, y as i32, (x + 2 * FP) as i32, y as i32)
        );

        let mut particles = ImpactParticles::new();
        particles.particles.push(Particle {
            x,
            y,
            height: 0,
            prev_x: x,
            prev_y: y,
            prev_height: 0,
            vx: 2 * FP,
            vy: 0,
            vz: 0,
            layer: 1,
            life: 10,
            age: 0,
            kind: Kind::Debris,
            frame: 0,
            angle: 0,
            bounces: 0,
        });
        particles.tick(&world);
        assert_eq!(particles.particles[0].x, x);
        assert!(particles.particles[0].vx < 0);
    }

    #[test]
    fn particles_bounce_off_nearby_vehicles() {
        let mut world = world();
        world.cars.push(car_info());
        world.traffic.cars[0] = Car {
            x: 12 << 21,
            y: 12 << 21,
            layer: 1,
            face: 64,
            model: 0,
            ..Default::default()
        };
        world.traffic.n = 1;
        let x = (12 * 32 - 18) << 16;
        let y = (12 * 32) << 16;
        let mut particles = ImpactParticles::new();
        particles.particles.push(Particle {
            x,
            y,
            height: 0,
            prev_x: x,
            prev_y: y,
            prev_height: 0,
            vx: 4 * FP,
            vy: 0,
            vz: 0,
            layer: 1,
            life: 10,
            age: 0,
            kind: Kind::Debris,
            frame: 0,
            angle: 0,
            bounces: 0,
        });

        assert!(vehicle_hit(&world, &particles.particles[0], x + 4 * FP, y));
        particles.tick(&world);
        assert_eq!(particles.particles[0].x, x);
        assert!(particles.particles[0].vx < 0);
    }
}
