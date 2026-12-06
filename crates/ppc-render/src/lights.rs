//! Instanced additive dynamic light splats: car headlights, taillights,
//! streetlights, traffic light halos, emergency siren strobes, fires, and
//! explosions.
//!
//! WebGL2-safe: uses a single instanced vertex buffer and additive blending
//! against the scene's depth buffer (`LessEqual`, no depth write).

use ppc_formats::cmp::{Cmp, Face, MAP_DIM, MAP_LAYERS};

use crate::camera::Camera;
use crate::city::DEPTH_FORMAT;

/// Build a `256×256` `R8Uint` city heightmap (64 KB) storing each column's
/// highest solid (non-flat) block top in layers (`0..=6`, 64 px per layer).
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
                    top = (z + 1) as u8;
                    break;
                }
            }
            out[by * MAP_DIM + bx] = top;
        }
    }
    out
}

/// One dynamic light quad to draw. 48 bytes.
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
}

impl LightInstance {
    /// Omnidirectional radial light pool on the ground/air.
    pub fn point(pos: [f32; 3], radius: f32, color: [f32; 3], intensity: f32) -> Self {
        Self {
            pos_radius: [pos[0], pos[1], pos[2], radius],
            color_intensity: [color[0], color[1], color[2], intensity],
            dir_cone: [0.0, -1.0, -2.0, 0.0],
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
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    camera: [f32; 4],
}

/// Additive dynamic light-splat pipeline.
pub struct LightRenderer {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    globals: wgpu::Buffer,
    heightmap: wgpu::Texture,
    instances: wgpu::Buffer,
    capacity: usize,
    count: u32,
}

impl LightRenderer {
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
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
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lights"),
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
                    blend: Some(additive),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let capacity = 512;
        Self {
            pipeline,
            bind_group,
            globals,
            heightmap,
            instances: Self::instance_buffer(device, capacity),
            capacity,
            count: 0,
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

    /// Upload this frame's camera and light splats.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        camera: &Camera,
        aspect: f32,
        lights: &[LightInstance],
    ) {
        self.count = lights.len() as u32;
        if lights.is_empty() {
            return;
        }
        let g = Globals {
            view_proj: camera.view_proj(aspect).to_cols_array_2d(),
            camera: camera.eye.extend(1.0).to_array(),
        };
        queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));
        if lights.len() > self.capacity {
            self.capacity = lights.len().next_power_of_two();
            self.instances = Self::instance_buffer(device, self.capacity);
        }
        queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(lights));
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        pass.draw(0..6, 0..self.count);
    }
}
