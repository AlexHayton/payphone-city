//! Instanced additive dynamic light splats: car headlights, taillights,
//! streetlights, traffic light halos, emergency siren strobes, fires, and
//! explosions.
//!
//! WebGL2-safe: uses a single instanced vertex buffer and additive blending
//! against the scene's depth buffer (`LessEqual`, no depth write).

use ppc_formats::cmp::{Cmp, Face, MAP_DIM, MAP_LAYERS};

use crate::camera::Camera;
use crate::city::{DEPTH_FORMAT, SSR_GBUF_FORMAT};

/// Build a `256×256` `R8Uint` city heightmap (64 KB) storing each column's
/// highest solid (non-flat) block top in layers (`0..=6`, 64 px per layer).
/// A ramp counts from its foot: its surface climbs through its block, and
/// were the block's top its height, the ramp's own column would shade the
/// road on it from every light down there (car headlights going uphill).
pub fn build_heightmap(map: &Cmp) -> Vec<u8> {
    let mut out = vec![0u8; MAP_DIM * MAP_DIM];
    for by in 0..MAP_DIM {
        for bx in 0..MAP_DIM {
            let h = map.column_height(bx, by).min(MAP_LAYERS);
            let mut top = 0u8;
            for z in (0..h).rev() {
                if let Some(b) = map.block(bx, by, z)
                    && b.face(Face::Lid) != 0
                    && !b.is_flat()
                {
                    top = if b.slope() == 0 { z + 1 } else { z } as u8;
                    break;
                }
            }
            out[by * MAP_DIM + bx] = top;
        }
    }
    out
}

/// One dynamic light quad to draw. 64 bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct LightInstance {
    /// World `x, y, z` in map pixels, then `radius` (half-size in map pixels).
    pub pos_radius: [f32; 4],
    /// Linear `r, g, b`, then `intensity`.
    pub color_intensity: [f32; 4],
    /// `xy`: forward unit vector for cones; `z`: `cos(half_angle)` (`<= -1.0`
    /// for omnidirectional point light); `w`: cone edge softness.
    pub dir_cone: [f32; 4],
    /// `xy`: how far the quad climbs per map pixel east and south, so a
    /// beam can lie along a ramp instead of under it; `zw` unused.
    pub rise: [f32; 4],
}

impl LightInstance {
    /// Omnidirectional radial light pool on the ground/air.
    pub fn point(pos: [f32; 3], radius: f32, color: [f32; 3], intensity: f32) -> Self {
        Self {
            pos_radius: [pos[0], pos[1], pos[2], radius],
            color_intensity: [color[0], color[1], color[2], intensity],
            dir_cone: [0.0, -1.0, -2.0, 0.0],
            rise: [0.0; 4],
        }
    }

    /// Directional spotlight cone (e.g., car headlight beam).
    /// `dir` is a 2D unit vector in world `(x east, y south)` space.
    pub fn cone(
        pos: [f32; 3],
        radius: f32,
        color: [f32; 3],
        intensity: f32,
        dir: [f32; 2],
        cos_half_angle: f32,
        softness: f32,
    ) -> Self {
        Self {
            pos_radius: [pos[0], pos[1], pos[2], radius],
            color_intensity: [color[0], color[1], color[2], intensity],
            dir_cone: [dir[0], dir[1], cos_half_angle, softness],
            rise: [0.0; 4],
        }
    }

    /// This cone tilted to climb `per_px` map pixels for each pixel it
    /// reaches forward (falls, if negative): a headlight beam along a ramp.
    pub fn climbing(mut self, per_px: f32) -> Self {
        let [dx, dy, ..] = self.dir_cone;
        self.rise = [dx * per_px, dy * per_px, 0.0, 0.0];
        self
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    camera: [f32; 4],
}

/// Procedural `128×128` `R8Unorm` twin-beam automotive headlight stencil/gobo
/// texture. `u = 0.5` is the car centreline (spanning `±0.56 * radius`
/// laterally) and `v = 0..1` runs forward from the lamp origin to full throw.
const GOBO_SIZE: u32 = 128;

fn build_headlight_gobo() -> Vec<u8> {
    let n = GOBO_SIZE as usize;
    let mut data = vec![0u8; n * n];
    let smoothstep = |e0: f32, e1: f32, x: f32| -> f32 {
        let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let half_w_ratio = 0.56_f32;
    // Left and right headlamp centres spaced ~±7.5 px at radius ~148 px.
    let lamp_u_off = 0.046_f32;

    for y in 0..n {
        let v = (y as f32 + 0.5) / n as f32;
        let back_fade = smoothstep(0.0, 0.025, v);
        for x in 0..n {
            let u = (x as f32 + 0.5) / n as f32;
            let side_fade = smoothstep(0.0, 0.08, u) * smoothstep(1.0, 0.92, u);
            let mut sum = 0.0_f32;

            for side in [-1.0_f32, 1.0_f32] {
                let u_lamp = 0.5 + side * lamp_u_off;
                let dx = (u - u_lamp) * 2.0 * half_w_ratio;
                let dy = v;
                let r = (dx * dx + dy * dy).sqrt();
                if r >= 1.0 {
                    continue;
                }
                // Slight outward toe (~2.5°) so twin beams illuminate the full lane.
                let angle = dx.atan2(dy.max(0.0001)) - side * 0.045;
                let radial_end = smoothstep(1.0, 0.70, r);

                // 1. Focused halogen hot-spot core (distinct twin lanes down the road).
                let core_ang = (-0.5 * (angle / 0.135).powi(2)).exp();
                let core_dist = (1.0 - r).max(0.0).powf(1.45);
                let core = core_ang * core_dist * 0.85;

                // 2. Wider low-beam optical spill illuminating lane edges & kerbs.
                let spill_ang = (-0.5 * (angle / 0.30).powi(2)).exp();
                let spill_dist = (1.0 - r).max(0.0).powf(2.15);
                let spill = spill_ang * spill_dist * 0.42;

                // 3. Bright close-range lens flare just outside each headlamp.
                let flare_ang = (-0.5 * (angle / 0.48).powi(2)).exp();
                let flare = flare_ang * (-r * 7.0).exp() * 0.72;

                // Subtle 1990s fluted glass reflector ribbing.
                let ribs = 0.94 + 0.06 * (angle * 28.0).cos();

                sum += (core + spill + flare) * ribs * radial_end;
            }

            // Soft knee where the left and right beams overlap down-range.
            let combined = (sum / (1.0 + 0.22 * sum)) * back_fade * side_fade;
            data[y * n + x] = (combined.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    data
}

/// Additive dynamic light-splat pipeline.
pub struct LightRenderer {
    pipeline: wgpu::RenderPipeline,
    /// Same shader/layout as `pipeline`, but tests `stencil == 0` so car
    /// headlight cones are pixel-perfectly obscured by the car's own sprite.
    headlight_pipeline: wgpu::RenderPipeline,
    ssr_pipeline: wgpu::RenderPipeline,
    ssr_headlight_pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    globals: wgpu::Buffer,
    heightmap: wgpu::Texture,
    instances: wgpu::Buffer,
    staged: Vec<LightInstance>,
    capacity: usize,
    point_count: u32,
    cone_count: u32,
}

impl LightRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
    ) -> Self {
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("light globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let heightmap = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("city heightmap"),
            size: wgpu::Extent3d {
                width: MAP_DIM as u32,
                height: MAP_DIM as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let heightmap_view = heightmap.create_view(&wgpu::TextureViewDescriptor::default());
        let gobo_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("headlight gobo"),
            size: wgpu::Extent3d {
                width: GOBO_SIZE,
                height: GOBO_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let gobo_data = build_headlight_gobo();
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &gobo_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &gobo_data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(GOBO_SIZE),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: GOBO_SIZE,
                height: GOBO_SIZE,
                depth_or_array_layers: 1,
            },
        );
        let gobo_view = gobo_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let gobo_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("headlight gobo sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lights"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lights"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&heightmap_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&gobo_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&gobo_sampler),
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lights.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/lights.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lights"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let attributes = [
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
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 32,
                shader_location: 2,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 48,
                shader_location: 3,
            },
        ];
        let additive = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let make_pipeline = |label, entry, stencil, targets: &[Option<wgpu::ColorTargetState>]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<LightInstance>() as u64,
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
                    stencil,
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let color_target = Some(wgpu::ColorTargetState {
            format: target_format,
            blend: Some(additive),
            write_mask: wgpu::ColorWrites::ALL,
        });
        let gbuf_preserve_target = Some(wgpu::ColorTargetState {
            format: SSR_GBUF_FORMAT,
            blend: Some(additive),
            write_mask: wgpu::ColorWrites::ALL,
        });
        let pipeline = make_pipeline(
            "lights",
            "fs_main",
            wgpu::StencilState::default(),
            std::slice::from_ref(&color_target),
        );
        let mask_face = wgpu::StencilFaceState {
            compare: wgpu::CompareFunction::Equal,
            fail_op: wgpu::StencilOperation::Keep,
            depth_fail_op: wgpu::StencilOperation::Keep,
            pass_op: wgpu::StencilOperation::Keep,
        };
        let headlight_stencil = wgpu::StencilState {
            front: mask_face,
            back: mask_face,
            read_mask: 0xff,
            write_mask: 0x00,
        };
        let headlight_pipeline = make_pipeline(
            "lights (headlight stencil)",
            "fs_main",
            headlight_stencil.clone(),
            std::slice::from_ref(&color_target),
        );
        let ssr_targets = [color_target, gbuf_preserve_target];
        let ssr_pipeline = make_pipeline(
            "lights (ssr)",
            "fs_main_ssr",
            wgpu::StencilState::default(),
            &ssr_targets,
        );
        let ssr_headlight_pipeline = make_pipeline(
            "lights (ssr headlight stencil)",
            "fs_main_ssr",
            headlight_stencil,
            &ssr_targets,
        );
        let capacity = 512;
        Self {
            pipeline,
            headlight_pipeline,
            ssr_pipeline,
            ssr_headlight_pipeline,
            bind_group,
            globals,
            heightmap,
            instances: Self::instance_buffer(device, capacity),
            staged: Vec::with_capacity(capacity),
            capacity,
            point_count: 0,
            cone_count: 0,
        }
    }

    /// Upload a `256×256` heightmap built by [`build_heightmap`].
    pub fn update_heightmap(&self, queue: &wgpu::Queue, data: &[u8]) {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.heightmap,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(MAP_DIM as u32),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: MAP_DIM as u32,
                height: MAP_DIM as u32,
                depth_or_array_layers: 1,
            },
        );
    }

    fn instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("light instances"),
            size: (capacity * std::mem::size_of::<LightInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// Upload this frame's camera and light splats, partitioning omnidirectional
    /// lights (drawn over everything) from directional headlight cones (masked
    /// by the car sprite stencil so beams never bleed onto the bonnet).
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        camera: &Camera,
        aspect: f32,
        lights: &[LightInstance],
    ) {
        self.staged.clear();
        if lights.is_empty() {
            self.point_count = 0;
            self.cone_count = 0;
            return;
        }
        for l in lights {
            if l.dir_cone[2] <= -0.99 {
                self.staged.push(*l);
            }
        }
        self.point_count = self.staged.len() as u32;
        for l in lights {
            if l.dir_cone[2] > -0.99 {
                self.staged.push(*l);
            }
        }
        self.cone_count = (self.staged.len() as u32) - self.point_count;

        let g = Globals {
            view_proj: camera.view_proj(aspect).to_cols_array_2d(),
            camera: camera.eye.extend(1.0).to_array(),
        };
        queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));
        if self.staged.len() > self.capacity {
            self.capacity = self.staged.len().next_power_of_two();
            self.instances = Self::instance_buffer(device, self.capacity);
        }
        queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(&self.staged));
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_with_pipelines(pass, &self.pipeline, &self.headlight_pipeline);
    }

    pub fn draw_ssr(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_with_pipelines(pass, &self.ssr_pipeline, &self.ssr_headlight_pipeline);
    }

    fn draw_with_pipelines(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
        headlight_pipeline: &wgpu::RenderPipeline,
    ) {
        if self.point_count == 0 && self.cone_count == 0 {
            return;
        }
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        if self.point_count > 0 {
            pass.set_pipeline(pipeline);
            pass.draw(0..6, 0..self.point_count);
        }
        if self.cone_count > 0 {
            pass.set_pipeline(headlight_pipeline);
            pass.set_stencil_reference(0);
            pass.draw(0..6, self.point_count..(self.point_count + self.cone_count));
        }
    }
}
