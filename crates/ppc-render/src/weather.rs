//! 3D parallax rain renderer, WebGL2-safe and zero-CPU-buffer.

use glam::Vec3;

use crate::camera::Camera;
use crate::city::DEPTH_FORMAT;

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct RainGlobals {
    view_proj: [[f32; 4]; 4],
    camera_time: [f32; 4],
    params: [f32; 4],
    color: [f32; 4],
}

/// Procedural 3D rain streaks drawn over the scene.
pub struct WeatherRenderer {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    globals: wgpu::Buffer,
    drop_count: u32,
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
        Self {
            pipeline,
            bind_group,
            globals,
            drop_count: 0,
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

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.drop_count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..6, 0..self.drop_count);
    }
}
