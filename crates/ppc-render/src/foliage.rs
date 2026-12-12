//! Leaves, grass clippings and dirt puffs kicked up by cars driving fast
//! across grassy fields: render-only instanced particles, WebGL2-safe.

use glam::Vec3;

use crate::camera::Camera;
use crate::city::DEPTH_FORMAT;

const MAX_PARTICLES: usize = 384;

/// Below this speed (world pixels per second) tyres leave the turf alone.
const MIN_SPEED: f32 = 50.0;

/// Particle kinds understood by `foliage.wgsl`.
mod kind {
    pub const DUST: f32 = 0.0;
    pub const LEAF: f32 = 1.0;
    pub const BLADE: f32 = 2.0;
}

/// Leaf and grass-clipping colours (display space): mostly greens with a few
/// dry and autumn leaves mixed in.
const PALETTE: [[f32; 3]; 7] = [
    [0.20, 0.36, 0.14],
    [0.26, 0.44, 0.17],
    [0.15, 0.29, 0.11],
    [0.36, 0.48, 0.18],
    [0.46, 0.42, 0.16],
    [0.50, 0.32, 0.12],
    [0.38, 0.24, 0.10],
];

/// Dry dirt/chaff puff colour (display space).
const DUST_COLOR: [f32; 3] = [0.46, 0.40, 0.29];

/// A moving vehicle on grass.
#[derive(Debug, Clone, Copy)]
pub struct GrassCar {
    pub pos: [f32; 3],
    /// Horizontal velocity in world pixels per second.
    pub vel_xy: [f32; 2],
    /// Unit forward direction in world XY.
    pub fwd: [f32; 2],
    /// Unit right direction in world XY.
    pub right: [f32; 2],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Instance {
    pos_size: [f32; 4],
    props: [f32; 4],
    color: [f32; 4],
}

struct Particle {
    pos: Vec3,
    vel: Vec3,
    age: f32,
    max_age: f32,
    start_size: f32,
    end_size: f32,
    alpha: f32,
    kind: f32,
    /// Surface height the particle settles on.
    ground_z: f32,
    gravity: f32,
    /// Horizontal air drag per second.
    drag: f32,
    color: Vec3,
    /// Leaf/blade heading (radians) and its spin rate.
    spin: f32,
    spin_rate: f32,
    /// Tumble phase: leaves flip edge-on and back as they flutter.
    flutter: f32,
    flutter_rate: f32,
    landed: bool,
}

fn smooth01(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn next_rand(state: &mut u64) -> f32 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (((z ^ (z >> 31)) >> 40) as f32) * (1.0 / (1u32 << 24) as f32)
}

/// Grass and leaf debris thrown up behind fast cars on fields.
pub struct FoliageRenderer {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    globals: wgpu::Buffer,
    instance_buf: wgpu::Buffer,
    particles: Vec<Particle>,
    instances: Vec<Instance>,
    last_seconds: Option<f64>,
    rng: u64,
}

impl FoliageRenderer {
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("foliage globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let instance_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("foliage instances"),
            size: (MAX_PARTICLES * std::mem::size_of::<Instance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("foliage"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("foliage"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            }],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("foliage.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/foliage.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("foliage"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let attr = |offset: u64, shader_location: u32| wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset,
            shader_location,
        };
        let attributes = [attr(0, 0), attr(16, 1), attr(32, 2)];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("foliage"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Instance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &attributes,
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            bind_group,
            globals,
            instance_buf,
            particles: Vec::with_capacity(MAX_PARTICLES),
            instances: Vec::with_capacity(MAX_PARTICLES),
            last_seconds: None,
            rng: 0x1EAF_6A55_1997_D1A7,
        }
    }

    /// Step, emit and upload debris for this frame. `light` scales the
    /// debris colours for time of day; `wetness` (`0..1`) suppresses dust.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        camera: &Camera,
        aspect: f32,
        seconds: f64,
        wetness: f32,
        light: Vec3,
        cars: &[GrassCar],
    ) {
        let dt = self
            .last_seconds
            .map_or(0.016, |prev| (seconds - prev).clamp(0.0, 0.05) as f32);
        self.last_seconds = Some(seconds);

        self.particles.retain_mut(|p| {
            p.age += dt;
            if p.age >= p.max_age {
                return false;
            }
            if p.landed {
                return true;
            }
            p.pos += p.vel * dt;
            let drag = (1.0 - dt * p.drag).clamp(0.0, 1.0);
            p.vel.x *= drag;
            p.vel.y *= drag;
            // Air holds leaves up: cap the sink rate.
            p.vel.z = (p.vel.z - p.gravity * dt).max(-34.0);
            p.spin += p.spin_rate * dt;
            p.flutter += p.flutter_rate * dt;
            if p.pos.z < p.ground_z {
                // Settle on the grass and fade out where it fell.
                p.pos.z = p.ground_z;
                p.landed = true;
                p.vel = Vec3::ZERO;
                p.max_age = p.max_age.min(p.age + 0.35);
            }
            true
        });

        if dt > 0.0001 {
            self.emit(dt, wetness, cars);
        }

        self.instances.clear();
        for p in &self.particles {
            let t = (p.age / p.max_age).clamp(0.0, 1.0);
            let size = p.start_size + (p.end_size - p.start_size) * t;
            // Solid for most of the flight, then fades.
            let fade = 1.0 - smooth01((t - 0.6) / 0.4);
            let fade_in = (t * 14.0).min(1.0);
            let (size, stretch) = if p.kind == kind::DUST {
                (size, 1.0)
            } else {
                // `size` is the width; tumbling squashes it toward edge-on
                // while the length stays.
                let aspect = if p.kind == kind::BLADE { 3.2 } else { 1.7 };
                let flip = if p.landed {
                    1.0
                } else {
                    p.flutter.cos().abs().max(0.18)
                };
                let width = size * flip;
                (width, (size * aspect / width).min(12.0))
            };
            let col = p.color * light;
            self.instances.push(Instance {
                pos_size: [p.pos.x, p.pos.y, p.pos.z, size],
                props: [p.alpha * fade * fade_in, p.kind, p.spin, stretch],
                color: [col.x, col.y, col.z, 1.0],
            });
        }

        if !self.instances.is_empty() {
            let g = Globals {
                view_proj: camera.view_proj(aspect).to_cols_array_2d(),
            };
            queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));
            queue.write_buffer(&self.instance_buf, 0, bytemuck::cast_slice(&self.instances));
        }
    }

    fn emit(&mut self, dt: f32, wetness: f32, cars: &[GrassCar]) {
        let dust_chance = 0.22 * (1.0 - wetness / 0.5).clamp(0.0, 1.0);
        for car in cars {
            let speed = (car.vel_xy[0] * car.vel_xy[0] + car.vel_xy[1] * car.vel_xy[1]).sqrt();
            if speed < MIN_SPEED {
                continue;
            }
            // Faster -> more debris, thrown higher and further.
            let speed_t = ((speed - MIN_SPEED) / 230.0).clamp(0.0, 1.5);
            let rate = speed_t * (0.5 + 1.2 * speed_t) * 120.0;
            let expected = rate * dt;
            let extra = u32::from(next_rand(&mut self.rng) < expected.fract());
            let count = (expected.floor() as u32 + extra).min(8);

            for _ in 0..count {
                if self.particles.len() >= MAX_PARTICLES {
                    return;
                }
                let r = &mut self.rng;
                let side = if next_rand(r) < 0.5 { -1.0_f32 } else { 1.0 };
                // Mostly the rear wheels churn up the turf.
                let axle = if next_rand(r) < 0.75 { -10.0 } else { 9.0 };
                let lateral = side * (6.5 + next_rand(r) * 3.0);
                let along = axle + (next_rand(r) - 0.5) * 6.0;
                let origin = Vec3::new(
                    car.pos[0] + car.fwd[0] * along + car.right[0] * lateral,
                    car.pos[1] + car.fwd[1] * along + car.right[1] * lateral,
                    car.pos[2] + 1.0 + next_rand(r) * 2.0,
                );

                // Thrown up and back in a rooster tail, fanning out a little.
                let out_spd = (6.0 + speed * 0.10) * (0.3 + next_rand(r) * 0.9);
                let back_spd = (16.0 + speed * 0.30) * (0.45 + next_rand(r) * 0.8);
                let up_spd = (30.0 + speed * 0.20) * (0.55 + next_rand(r) * 0.7);
                let vel = Vec3::new(
                    car.vel_xy[0] * 0.2 + car.right[0] * side * out_spd - car.fwd[0] * back_spd,
                    car.vel_xy[1] * 0.2 + car.right[1] * side * out_spd - car.fwd[1] * back_spd,
                    up_spd,
                );

                let roll = next_rand(r);
                let mut p = Particle {
                    pos: origin,
                    vel,
                    age: 0.0,
                    max_age: 1.0,
                    start_size: 1.0,
                    end_size: 1.0,
                    alpha: 0.95,
                    kind: kind::LEAF,
                    ground_z: car.pos[2] + 0.5,
                    gravity: 95.0,
                    drag: 2.2,
                    color: Vec3::ONE,
                    spin: next_rand(r) * std::f32::consts::TAU,
                    spin_rate: (next_rand(r) - 0.5) * 16.0,
                    flutter: next_rand(r) * std::f32::consts::TAU,
                    flutter_rate: 5.0 + next_rand(r) * 9.0,
                    landed: false,
                };
                if roll < dust_chance {
                    // Soft dirt/chaff puff that hangs in the air briefly.
                    p.kind = kind::DUST;
                    p.color = Vec3::from(DUST_COLOR);
                    p.start_size = 3.0 + speed_t * 2.0;
                    p.end_size = 9.0 + speed_t * 6.0;
                    p.max_age = 0.45 + next_rand(r) * 0.35;
                    p.alpha = (0.18 + speed_t * 0.14).min(0.36);
                    p.vel *= 0.45;
                    p.gravity = 12.0;
                    p.drag = 3.2;
                } else {
                    let idx =
                        ((next_rand(r) * PALETTE.len() as f32) as usize).min(PALETTE.len() - 1);
                    p.color = Vec3::from(PALETTE[idx]) * (0.85 + next_rand(r) * 0.3);
                    if roll < dust_chance + (1.0 - dust_chance) * 0.55 {
                        // Torn grass clipping: thin blade, falls fairly fast.
                        p.kind = kind::BLADE;
                        p.start_size = 0.7 + next_rand(r) * 0.4;
                        p.max_age = 0.7 + next_rand(r) * 0.4;
                        p.gravity = 140.0;
                    } else {
                        // Leaf: lighter, flutters and drifts down slowly.
                        p.kind = kind::LEAF;
                        p.start_size = 1.3 + next_rand(r) * 0.8;
                        p.max_age = 1.1 + next_rand(r) * 0.7;
                        p.drag = 3.0;
                    }
                    p.end_size = p.start_size;
                }
                self.particles.push(p);
            }
        }
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.instances.is_empty() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.instance_buf.slice(..));
        pass.draw(0..6, 0..self.instances.len() as u32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn car(speed: f32) -> GrassCar {
        GrassCar {
            pos: [1024.0, 1024.0, 64.0],
            vel_xy: [0.0, -speed],
            fwd: [0.0, -1.0],
            right: [1.0, 0.0],
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn fast_cars_on_grass_kick_up_visible_debris() {
        let gpu = match pollster::block_on(crate::Gpu::headless()) {
            Ok(gpu) => gpu,
            Err(crate::GpuError::Adapter(_)) => return,
            Err(e) => panic!("headless GPU: {e}"),
        };
        let size = (64, 64);
        let target = crate::offscreen::Offscreen::new(&gpu.device, size.0, size.1);
        let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut fx = FoliageRenderer::new(&gpu.device, crate::offscreen::OFFSCREEN_FORMAT);
        let depth = crate::city::DepthTarget::new(&gpu.device, size);
        let cam = Camera::top_down(Vec3::new(1024.0, 1050.0, 180.0));

        // Too slow: nothing.
        for i in 0..30 {
            fx.prepare(
                &gpu.queue,
                &cam,
                1.0,
                i as f64 / 60.0,
                0.0,
                Vec3::ONE,
                &[car(40.0)],
            );
        }
        assert!(fx.particles.is_empty());

        // Flat out: a rooster tail of leaves, blades and dust.
        for i in 30..60 {
            fx.prepare(
                &gpu.queue,
                &cam,
                1.0,
                i as f64 / 60.0,
                0.0,
                Vec3::ONE,
                &[car(260.0)],
            );
        }
        assert!(fx.particles.len() > 20, "{} particles", fx.particles.len());
        for k in [kind::DUST, kind::LEAF, kind::BLADE] {
            assert!(fx.particles.iter().any(|p| p.kind == k), "no kind {k}");
        }
        // Thrown behind the car (it drives toward -y).
        let behind = fx
            .particles
            .iter()
            .filter(|p| p.vel.y > 0.0 || p.landed)
            .count();
        assert!(behind * 2 > fx.particles.len());

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        {
            let mut pass =
                crate::city::begin_scene(&mut encoder, target.view(), &depth, wgpu::Color::BLACK);
            fx.draw(&mut pass);
        }
        gpu.queue.submit([encoder.finish()]);
        assert!(pollster::block_on(scope.pop()).is_none());
        let px = target.read(&gpu);
        let lit = px.chunks(4).filter(|p| p[0] > 8 || p[1] > 8).count();
        assert!(lit > 0, "no debris pixels drawn");

        // Everything settles and fades once the car leaves the grass.
        for i in 60..240 {
            fx.prepare(&gpu.queue, &cam, 1.0, i as f64 / 60.0, 0.0, Vec3::ONE, &[]);
        }
        assert!(fx.particles.is_empty());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn wet_grass_throws_no_dust() {
        let gpu = match pollster::block_on(crate::Gpu::headless()) {
            Ok(gpu) => gpu,
            Err(crate::GpuError::Adapter(_)) => return,
            Err(e) => panic!("headless GPU: {e}"),
        };
        let mut fx = FoliageRenderer::new(&gpu.device, crate::offscreen::OFFSCREEN_FORMAT);
        let cam = Camera::top_down(Vec3::new(1024.0, 1050.0, 180.0));
        for i in 0..60 {
            fx.prepare(
                &gpu.queue,
                &cam,
                1.0,
                i as f64 / 60.0,
                0.8,
                Vec3::ONE,
                &[car(260.0)],
            );
        }
        assert!(!fx.particles.is_empty());
        assert!(fx.particles.iter().all(|p| p.kind != kind::DUST));
    }
}
