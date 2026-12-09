//! 3D parallax rain and dynamic puddle splash renderer, WebGL2-safe.

use glam::Vec3;

use crate::camera::Camera;
use crate::city::DEPTH_FORMAT;

const MAX_SPLASH_PARTICLES: usize = 512;

/// CPU mirror of the procedural puddle field in `city.wgsl` so tyre splashes
/// trigger in the exact spots where puddles are visible on paved streets.
pub fn puddle_at(x: f32, y: f32, wetness: f32) -> f32 {
    if wetness <= 0.14 {
        return 0.0;
    }
    let hash2 = |ix: i32, iy: i32| -> f32 {
        let mut h = (ix as u32)
            .wrapping_mul(374_761_393)
            .wrapping_add((iy as u32).wrapping_mul(668_265_263));
        h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
        h ^= h >> 16;
        (h >> 8) as f32 * (1.0 / 16_777_216.0)
    };
    let value_noise = |px: f32, py: f32| -> f32 {
        let ix_f = px.floor();
        let iy_f = py.floor();
        let fx = px - ix_f;
        let fy = py - iy_f;
        let ix = ix_f as i32;
        let iy = iy_f as i32;
        let ux = fx * fx * (3.0 - 2.0 * fx);
        let uy = fy * fy * (3.0 - 2.0 * fy);
        let a = hash2(ix, iy);
        let b = hash2(ix + 1, iy);
        let c = hash2(ix, iy + 1);
        let d = hash2(ix + 1, iy + 1);
        let ab = a + (b - a) * ux;
        let cd = c + (d - c) * ux;
        ab + (cd - ab) * uy
    };
    let smoothstep = |e0: f32, e1: f32, v: f32| -> f32 {
        let t = ((v - e0) / (e1 - e0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let pn = value_noise(x * 0.013, y * 0.013) * 0.62
        + value_noise(x * 0.031 + 17.3, y * 0.031 + 9.1) * 0.38;
    let puddle_gate = smoothstep(0.14, 0.42, wetness);
    let thresh = 0.75 + (0.52 - 0.75) * wetness;
    smoothstep(thresh, thresh + 0.08, pn) * puddle_gate
}

/// Moving vehicle input for dynamic puddle splash emission.
#[derive(Debug, Clone, Copy)]
pub struct SplashCar {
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
struct RainGlobals {
    view_proj: [[f32; 4]; 4],
    camera_time: [f32; 4],
    params: [f32; 4],
    color: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SplashGlobals {
    view_proj: [[f32; 4]; 4],
    camera: [f32; 4],
    tint: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SplashInstance {
    pos_size: [f32; 4],
    props: [f32; 4],
}

struct SplashParticle {
    pos: Vec3,
    vel: Vec3,
    age: f32,
    max_age: f32,
    start_size: f32,
    end_size: f32,
    alpha: f32,
    kind: f32,
}

fn next_rand(state: &mut u64) -> f32 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (((z ^ (z >> 31)) >> 40) as f32) * (1.0 / (1u32 << 24) as f32)
}

/// Procedural 3D rain streaks and dynamic car puddle splashes drawn over the scene.
pub struct WeatherRenderer {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    globals: wgpu::Buffer,
    drop_count: u32,
    splash_pipeline: wgpu::RenderPipeline,
    splash_bind_group: wgpu::BindGroup,
    splash_globals: wgpu::Buffer,
    splash_buf: wgpu::Buffer,
    splash_particles: Vec<SplashParticle>,
    splash_instances: Vec<SplashInstance>,
    last_seconds: Option<f64>,
    rng: u64,
}

impl WeatherRenderer {
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rain globals"),
            size: std::mem::size_of::<RainGlobals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rain"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rain"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            }],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rain.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/rain.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rain"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("rain"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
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
        let splash_globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("splash globals"),
            size: std::mem::size_of::<SplashGlobals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let splash_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("splash instances"),
            size: (MAX_SPLASH_PARTICLES * std::mem::size_of::<SplashInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let splash_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("splash"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: splash_globals.as_entire_binding(),
            }],
        });
        let splash_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("splash.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/splash.wgsl").into()),
        });
        let splash_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("splash"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &splash_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<SplashInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &[
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x4,
                            offset: 0,
                            shader_location: 0,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x4,
                            offset: 16,
                            shader_location: 1,
                        },
                    ],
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
                module: &splash_shader,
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
            drop_count: 0,
            splash_pipeline,
            splash_bind_group,
            splash_globals,
            splash_buf,
            splash_particles: Vec::with_capacity(MAX_SPLASH_PARTICLES),
            splash_instances: Vec::with_capacity(MAX_SPLASH_PARTICLES),
            last_seconds: None,
            rng: 0x51A5_4000_1997_CAFE,
        }
    }

    /// Update the rain volume for this frame. `intensity` in `0.0..=1.0`.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        camera: &Camera,
        aspect: f32,
        seconds: f64,
        intensity: f32,
        wind: f32,
        tint: Vec3,
    ) {
        if intensity <= 0.01 {
            self.drop_count = 0;
            return;
        }
        self.drop_count = (intensity.clamp(0.0, 1.0) * 900.0) as u32;
        let half_xy = (camera.eye.z * 0.95).clamp(320.0, 900.0);
        let box_h = (camera.eye.z - 120.0).clamp(240.0, 560.0);
        let g = RainGlobals {
            view_proj: camera.view_proj(aspect).to_cols_array_2d(),
            camera_time: [
                camera.eye.x,
                camera.eye.y,
                camera.eye.z,
                (seconds % 3600.0) as f32,
            ],
            params: [intensity, half_xy, box_h, wind],
            color: [tint.x, tint.y, tint.z, 0.55],
        };
        queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));
    }

    /// Step and upload dynamic car-puddle splash particles for this frame.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_splashes(
        &mut self,
        queue: &wgpu::Queue,
        camera: &Camera,
        aspect: f32,
        seconds: f64,
        wetness: f32,
        tint: Vec3,
        cars: &[SplashCar],
    ) {
        let dt = self
            .last_seconds
            .map_or(0.016, |prev| (seconds - prev).clamp(0.0, 0.05) as f32);
        self.last_seconds = Some(seconds);

        // Advance existing splash particles with gravity & air drag.
        let drag = (1.0 - dt * 2.6).clamp(0.0, 1.0);
        self.splash_particles.retain_mut(|p| {
            p.age += dt;
            if p.age >= p.max_age {
                return false;
            }
            p.pos += p.vel * dt;
            p.vel.x *= drag;
            p.vel.y *= drag;
            p.vel.z -= 165.0 * dt;
            if p.pos.z < 1.0 {
                p.pos.z = 1.0;
                p.vel.z = p.vel.z.abs() * 0.12;
            }
            true
        });

        // Emit new spray/droplets from fast-moving cars rolling through puddles.
        if wetness > 0.14 && dt > 0.0001 {
            for car in cars {
                let speed = (car.vel_xy[0] * car.vel_xy[0] + car.vel_xy[1] * car.vel_xy[1]).sqrt();
                if speed < 38.0 {
                    continue;
                }
                let puddle = puddle_at(car.pos[0], car.pos[1], wetness);
                if puddle < 0.08 {
                    continue;
                }
                // Faster speed -> exponentially richer spray, wider fan, taller arc.
                let speed_t = ((speed - 38.0) / 240.0).clamp(0.0, 1.5);
                let rate = speed_t * (0.45 + 1.35 * speed_t) * puddle * 145.0;
                let expected = rate * dt;
                let whole = expected.floor() as u32;
                let extra = u32::from(next_rand(&mut self.rng) < expected.fract());
                let count = (whole + extra).min(10);

                for _ in 0..count {
                    if self.splash_particles.len() >= MAX_SPLASH_PARTICLES {
                        break;
                    }
                    let side = if next_rand(&mut self.rng) < 0.5 {
                        -1.0_f32
                    } else {
                        1.0
                    };
                    // Emit mostly around the rear & front wheel arches.
                    let axle = if next_rand(&mut self.rng) < 0.65 {
                        -10.0
                    } else {
                        9.0
                    };
                    let lateral_off = side * (7.5 + next_rand(&mut self.rng) * 2.5);
                    let jitter_f = (next_rand(&mut self.rng) - 0.5) * 6.0;
                    let origin = Vec3::new(
                        car.pos[0] + car.fwd[0] * (axle + jitter_f) + car.right[0] * lateral_off,
                        car.pos[1] + car.fwd[1] * (axle + jitter_f) + car.right[1] * lateral_off,
                        car.pos[2] + 2.5 + next_rand(&mut self.rng) * 2.5,
                    );

                    let is_droplet = next_rand(&mut self.rng) < 0.55;
                    let out_spd = (24.0 + speed * 0.28) * (0.65 + next_rand(&mut self.rng) * 0.75);
                    let back_spd = (10.0 + speed * 0.14) * (0.5 + next_rand(&mut self.rng) * 0.8);
                    let up_spd = (22.0 + speed * 0.16) * (0.65 + next_rand(&mut self.rng) * 0.75);
                    let vel = Vec3::new(
                        car.vel_xy[0] * 0.25 + car.right[0] * (side * out_spd)
                            - car.fwd[0] * back_spd,
                        car.vel_xy[1] * 0.25 + car.right[1] * (side * out_spd)
                            - car.fwd[1] * back_spd,
                        up_spd,
                    );
                    let (start_size, end_size, max_age, alpha, kind) = if is_droplet {
                        (
                            1.8 + speed_t * 1.4,
                            1.2 + speed_t * 1.0,
                            0.20 + next_rand(&mut self.rng) * 0.20,
                            (0.45 + speed_t * 0.30).min(0.82),
                            1.0,
                        )
                    } else {
                        (
                            3.2 + speed_t * 2.4,
                            8.5 + speed_t * 7.5,
                            0.28 + next_rand(&mut self.rng) * 0.24,
                            (0.24 + speed_t * 0.22).min(0.52),
                            0.0,
                        )
                    };
                    self.splash_particles.push(SplashParticle {
                        pos: origin,
                        vel,
                        age: 0.0,
                        max_age,
                        start_size,
                        end_size,
                        alpha,
                        kind,
                    });
                }
            }
        }

        self.splash_instances.clear();
        for p in &self.splash_particles {
            let t = (p.age / p.max_age).clamp(0.0, 1.0);
            let size = p.start_size + (p.end_size - p.start_size) * t;
            let fade = (1.0 - t) * (1.0 - t);
            let fade_in = (t * 8.0).min(1.0);
            let v_xy = (p.vel.x * p.vel.x + p.vel.y * p.vel.y).sqrt();
            let ang = p.vel.y.atan2(p.vel.x);
            let stretch = if p.kind > 0.5 {
                (1.0 + v_xy * 0.012).clamp(1.0, 2.6)
            } else {
                (1.0 + v_xy * 0.004).clamp(1.0, 1.45)
            };
            self.splash_instances.push(SplashInstance {
                pos_size: [p.pos.x, p.pos.y, p.pos.z, size],
                props: [p.alpha * fade * fade_in, p.kind, ang, stretch],
            });
        }

        if !self.splash_instances.is_empty() {
            let g = SplashGlobals {
                view_proj: camera.view_proj(aspect).to_cols_array_2d(),
                camera: [camera.eye.x, camera.eye.y, camera.eye.z, 0.0],
                tint: [tint.x, tint.y, tint.z, 1.0],
            };
            queue.write_buffer(&self.splash_globals, 0, bytemuck::bytes_of(&g));
            queue.write_buffer(
                &self.splash_buf,
                0,
                bytemuck::cast_slice(&self.splash_instances),
            );
        }
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if !self.splash_instances.is_empty() {
            pass.set_pipeline(&self.splash_pipeline);
            pass.set_bind_group(0, &self.splash_bind_group, &[]);
            pass.set_vertex_buffer(0, self.splash_buf.slice(..));
            pass.draw(0..6, 0..self.splash_instances.len() as u32);
        }
        if self.drop_count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..6, 0..self.drop_count);
    }
}
