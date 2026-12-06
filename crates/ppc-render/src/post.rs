//! Offscreen post-processing: selective quarter-res bloom (extract + separable
//! Gaussian blur) and final composite with subtle vignette and colour grading.
//!
//! WebGL2-safe: uses standard 8-bit render targets (`<= 2048px` for bloom) and
//! fullscreen-triangle passes with linear sampling.

use crate::ASSET_TEXTURE_MAX;
use crate::atmosphere::AtmosphereFrame;

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct PostUniform {
    bloom_vignette: [f32; 4],
    blur_grade: [f32; 4],
    tint: [f32; 4],
}

/// Parameters controlling the post-processing composite.
#[derive(Debug, Clone, Copy)]
pub struct PostParams {
    pub bloom: bool,
}

struct Targets {
    size: (u32, u32),
    bloom_size: (u32, u32),
    scene_view: wgpu::TextureView,
    bloom_a_view: wgpu::TextureView,
    bloom_b_view: wgpu::TextureView,
    extract_bg: wgpu::BindGroup,
    blur_h_bg: wgpu::BindGroup,
    blur_v_bg: wgpu::BindGroup,
    composite_bg: wgpu::BindGroup,
}

/// Offscreen scene target and bloom/grading pipelines.
pub struct PostProcessor {
    format: wgpu::TextureFormat,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    extract_pipeline: wgpu::RenderPipeline,
    blur_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,
    extract_uniform: wgpu::Buffer,
    blur_h_uniform: wgpu::Buffer,
    blur_v_uniform: wgpu::Buffer,
    composite_uniform: wgpu::Buffer,
    targets: Targets,
}

impl PostProcessor {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, size: (u32, u32)) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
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
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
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

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("post linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/post.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });

        let make_pipeline = |label: &str, entry: &str, target_fmt: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_fullscreen"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(target_fmt.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
        };

        let bloom_fmt = wgpu::TextureFormat::Rgba8Unorm;
        let extract_pipeline = make_pipeline("post extract", "fs_extract", bloom_fmt);
        let blur_pipeline = make_pipeline("post blur", "fs_blur", bloom_fmt);
        let composite_pipeline = make_pipeline("post composite", "fs_composite", format);

        let make_buf = |label: &str| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: std::mem::size_of::<PostUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let extract_uniform = make_buf("post extract uniform");
        let blur_h_uniform = make_buf("post blur h uniform");
        let blur_v_uniform = make_buf("post blur v uniform");
        let composite_uniform = make_buf("post composite uniform");

        let targets = Self::create_targets(
            device,
            &layout,
            &sampler,
            format,
            size,
            &extract_uniform,
            &blur_h_uniform,
            &blur_v_uniform,
            &composite_uniform,
        );

        Self {
            format,
            layout,
            sampler,
            extract_pipeline,
            blur_pipeline,
            composite_pipeline,
            extract_uniform,
            blur_h_uniform,
            blur_v_uniform,
            composite_uniform,
            targets,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn create_targets(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        extract_u: &wgpu::Buffer,
        blur_h_u: &wgpu::Buffer,
        blur_v_u: &wgpu::Buffer,
        composite_u: &wgpu::Buffer,
    ) -> Targets {
        let w = size.0.max(1);
        let h = size.1.max(1);
        let bw = (w / 4).clamp(1, ASSET_TEXTURE_MAX);
        let bh = (h / 4).clamp(1, ASSET_TEXTURE_MAX);

        let make_tex = |label: &str, tw: u32, th: u32, fmt: wgpu::TextureFormat| {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: tw,
                    height: th,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: fmt,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            tex.create_view(&wgpu::TextureViewDescriptor::default())
        };

        let scene_view = make_tex("post scene", w, h, format);
        let bloom_a_view = make_tex("post bloom a", bw, bh, wgpu::TextureFormat::Rgba8Unorm);
        let bloom_b_view = make_tex("post bloom b", bw, bh, wgpu::TextureFormat::Rgba8Unorm);

        let make_bg =
            |label: &str, buf: &wgpu::Buffer, src: &wgpu::TextureView, aux: &wgpu::TextureView| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(label),
                    layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(src),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(aux),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Sampler(sampler),
                        },
                    ],
                })
            };

        // Note: `aux` is unused by extract/blur, but keeping one shared layout
        // avoids duplicating bind group layouts. Never bind the render target itself!
        let extract_bg = make_bg("post extract", extract_u, &scene_view, &bloom_b_view);
        let blur_h_bg = make_bg("post blur h", blur_h_u, &bloom_a_view, &scene_view);
        let blur_v_bg = make_bg("post blur v", blur_v_u, &bloom_b_view, &scene_view);
        let composite_bg = make_bg("post composite", composite_u, &scene_view, &bloom_a_view);

        Targets {
            size: (w, h),
            bloom_size: (bw, bh),
            scene_view,
            bloom_a_view,
            bloom_b_view,
            extract_bg,
            blur_h_bg,
            blur_v_bg,
            composite_bg,
        }
    }

    /// Resize offscreen targets if the window changed size.
    pub fn fit(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        let clamped = (size.0.max(1), size.1.max(1));
        if self.targets.size != clamped {
            self.targets = Self::create_targets(
                device,
                &self.layout,
                &self.sampler,
                self.format,
                clamped,
                &self.extract_uniform,
                &self.blur_h_uniform,
                &self.blur_v_uniform,
                &self.composite_uniform,
            );
        }
    }

    /// The offscreen scene colour target to render `city` + `sprites` + `lights` + `weather` into.
    pub fn scene_view(&self) -> &wgpu::TextureView {
        &self.targets.scene_view
    }

    /// Run the selective bloom + composite passes onto `target_view`.
    pub fn render(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        atmo: &AtmosphereFrame,
        params: PostParams,
    ) {
        let (w, h) = self.targets.size;
        let (bw, bh) = self.targets.bloom_size;
        let night = atmo.night_factor;

        // Higher threshold in bright daylight so only truly bright lights/fires
        // bloom; lower threshold at Dusk/Night so headlights, sirens & streetlamps glow.
        let threshold = 0.62 - night * 0.24;
        let bloom_strength = if params.bloom {
            0.32 + night * 0.36 + atmo.rain_intensity * 0.12
        } else {
            0.0
        };

        // Subtle mood grading: slightly richer contrast at night/rain, gentle warm/cool kiss.
        let sat = 1.04 - atmo.rain_intensity * 0.08;
        let contrast = 1.02 + night * 0.03;
        let tint = [
            1.02 - night * 0.04,
            1.00 - night * 0.01,
            0.98 + night * 0.05,
            night,
        ];

        let extract_u = PostUniform {
            bloom_vignette: [threshold, 0.22, bloom_strength, 0.0],
            blur_grade: [1.0 / w as f32, 1.0 / h as f32, sat, contrast],
            tint,
        };
        let blur_h_u = PostUniform {
            bloom_vignette: [threshold, 0.22, bloom_strength, 0.0],
            blur_grade: [1.2 / bw as f32, 0.0, sat, contrast],
            tint,
        };
        let blur_v_u = PostUniform {
            bloom_vignette: [threshold, 0.22, bloom_strength, 0.0],
            blur_grade: [0.0, 1.2 / bh as f32, sat, contrast],
            tint,
        };
        let composite_u = PostUniform {
            bloom_vignette: [threshold, 0.22, bloom_strength, 0.0],
            blur_grade: [0.0, 0.0, sat, contrast],
            tint,
        };

        queue.write_buffer(&self.extract_uniform, 0, bytemuck::bytes_of(&extract_u));
        queue.write_buffer(&self.blur_h_uniform, 0, bytemuck::bytes_of(&blur_h_u));
        queue.write_buffer(&self.blur_v_uniform, 0, bytemuck::bytes_of(&blur_v_u));
        queue.write_buffer(&self.composite_uniform, 0, bytemuck::bytes_of(&composite_u));

        let run_pass = |encoder: &mut wgpu::CommandEncoder,
                        label: &str,
                        view: &wgpu::TextureView,
                        pipeline: &wgpu::RenderPipeline,
                        bg: &wgpu::BindGroup| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bg, &[]);
            pass.draw(0..3, 0..1);
        };

        if params.bloom {
            run_pass(
                encoder,
                "post extract",
                &self.targets.bloom_a_view,
                &self.extract_pipeline,
                &self.targets.extract_bg,
            );
            run_pass(
                encoder,
                "post blur h",
                &self.targets.bloom_b_view,
                &self.blur_pipeline,
                &self.targets.blur_h_bg,
            );
            run_pass(
                encoder,
                "post blur v",
                &self.targets.bloom_a_view,
                &self.blur_pipeline,
                &self.targets.blur_v_bg,
            );
        }

        run_pass(
            encoder,
            "post composite",
            target_view,
            &self.composite_pipeline,
            &self.targets.composite_bg,
        );
    }
}
