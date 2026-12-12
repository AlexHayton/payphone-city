//! Offscreen post-processing: selective quarter-res bloom (extract + separable
//! Gaussian blur) and final composite with subtle vignette and colour grading.
//!
//! WebGL2-safe: uses standard 8-bit render targets (`<= 2048px` for bloom) and
//! fullscreen-triangle passes with linear sampling.

use crate::ASSET_TEXTURE_MAX;
use crate::atmosphere::AtmosphereFrame;
use crate::camera::Camera;
use crate::city::{SSR_GBUF_FORMAT, SSR_MAX_DEPTH};

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct PostUniform {
    bloom_vignette: [f32; 4],
    blur_grade: [f32; 4],
    tint: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SsrUniform {
    view_proj: [[f32; 4]; 4],
    inv_view: [[f32; 4]; 4],
    camera_eye: [f32; 4],
    proj_info: [f32; 4],
    viewport_uv: [f32; 4],
    tex_size: [f32; 4],
    sky_col: [f32; 4],
    ssr_params: [f32; 4],
}

/// Parameters controlling the post-processing composite.
#[derive(Debug, Clone, Copy)]
pub struct PostParams {
    pub bloom: bool,
    pub ssr_source: bool,
}

/// Parameters controlling the screen-space reflection pass.
#[derive(Debug, Clone, Copy)]
pub struct SsrParams<'a> {
    pub camera: &'a Camera,
    pub aspect: f32,
    pub viewport: [u32; 4],
    pub atmo: &'a AtmosphereFrame,
    pub seconds: f64,
}

struct Targets {
    size: (u32, u32),
    bloom_size: (u32, u32),
    scene_view: wgpu::TextureView,
    gbuf_view: wgpu::TextureView,
    ssr_view: wgpu::TextureView,
    bloom_a_view: wgpu::TextureView,
    bloom_b_view: wgpu::TextureView,
    ssr_bg: wgpu::BindGroup,
    extract_bg: wgpu::BindGroup,
    extract_ssr_bg: wgpu::BindGroup,
    blur_h_bg: wgpu::BindGroup,
    blur_v_bg: wgpu::BindGroup,
    composite_bg: wgpu::BindGroup,
    composite_ssr_bg: wgpu::BindGroup,
}

/// Offscreen scene target and bloom/grading/SSR pipelines.
pub struct PostProcessor {
    format: wgpu::TextureFormat,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    ssr_pipeline: wgpu::RenderPipeline,
    extract_pipeline: wgpu::RenderPipeline,
    blur_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,
    ssr_uniform: wgpu::Buffer,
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
        let ssr_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ssr.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/ssr.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });

        let make_pipeline = |label: &str,
                             module: &wgpu::ShaderModule,
                             entry: &str,
                             target_fmt: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module,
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
                    module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(target_fmt.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
        };

        let bloom_fmt = wgpu::TextureFormat::Rgba8Unorm;
        let ssr_pipeline = make_pipeline("post ssr", &ssr_shader, "fs_ssr", format);
        let extract_pipeline = make_pipeline("post extract", &shader, "fs_extract", bloom_fmt);
        let blur_pipeline = make_pipeline("post blur", &shader, "fs_blur", bloom_fmt);
        let composite_pipeline = make_pipeline("post composite", &shader, "fs_composite", format);

        let make_buf = |label: &str, size: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let ssr_uniform = make_buf("post ssr uniform", std::mem::size_of::<SsrUniform>());
        let post_u_size = std::mem::size_of::<PostUniform>();
        let extract_uniform = make_buf("post extract uniform", post_u_size);
        let blur_h_uniform = make_buf("post blur h uniform", post_u_size);
        let blur_v_uniform = make_buf("post blur v uniform", post_u_size);
        let composite_uniform = make_buf("post composite uniform", post_u_size);

        let targets = Self::create_targets(
            device,
            &layout,
            &sampler,
            format,
            size,
            &ssr_uniform,
            &extract_uniform,
            &blur_h_uniform,
            &blur_v_uniform,
            &composite_uniform,
        );

        Self {
            format,
            layout,
            sampler,
            ssr_pipeline,
            extract_pipeline,
            blur_pipeline,
            composite_pipeline,
            ssr_uniform,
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
        ssr_u: &wgpu::Buffer,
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
        let gbuf_view = make_tex("post ssr gbuf", w, h, SSR_GBUF_FORMAT);
        let ssr_view = make_tex("post ssr out", w, h, format);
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
        let ssr_bg = make_bg("post ssr", ssr_u, &scene_view, &gbuf_view);
        let extract_bg = make_bg("post extract", extract_u, &scene_view, &bloom_b_view);
        let extract_ssr_bg = make_bg("post extract ssr", extract_u, &ssr_view, &bloom_b_view);
        let blur_h_bg = make_bg("post blur h", blur_h_u, &bloom_a_view, &scene_view);
        let blur_v_bg = make_bg("post blur v", blur_v_u, &bloom_b_view, &scene_view);
        let composite_bg = make_bg("post composite", composite_u, &scene_view, &bloom_a_view);
        let composite_ssr_bg = make_bg("post composite ssr", composite_u, &ssr_view, &bloom_a_view);

        Targets {
            size: (w, h),
            bloom_size: (bw, bh),
            scene_view,
            gbuf_view,
            ssr_view,
            bloom_a_view,
            bloom_b_view,
            ssr_bg,
            extract_bg,
            extract_ssr_bg,
            blur_h_bg,
            blur_v_bg,
            composite_bg,
            composite_ssr_bg,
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
                &self.ssr_uniform,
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

    /// The offscreen G-buffer target (linear depth, puddle mask, fog visibility) for SSR.
    pub fn gbuf_view(&self) -> &wgpu::TextureView {
        &self.targets.gbuf_view
    }

    /// The offscreen SSR output target before bloom/composite.
    pub fn ssr_view(&self) -> &wgpu::TextureView {
        &self.targets.ssr_view
    }

    /// Run screen-space puddle reflections from `scene_view` + `gbuf_view` onto `target_view`.
    pub fn render_ssr(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        params: SsrParams<'_>,
    ) {
        let (w, h) = self.targets.size;
        let view = params.camera.view();
        let proj = params.camera.projection(params.aspect);
        let vp = proj * view;
        let inv_view = view.inverse();
        let inv_p00 = 1.0 / proj.x_axis.x.max(1e-5);
        let inv_p11 = 1.0 / proj.y_axis.y.max(1e-5);
        let [vx, vy, vw, vh] = params.viewport;
        let u = SsrUniform {
            view_proj: vp.to_cols_array_2d(),
            inv_view: inv_view.to_cols_array_2d(),
            camera_eye: [
                params.camera.eye.x,
                params.camera.eye.y,
                params.camera.eye.z,
                params.atmo.wetness,
            ],
            proj_info: [
                inv_p00,
                inv_p11,
                params.atmo.rain_intensity,
                (params.seconds % 3600.0) as f32,
            ],
            viewport_uv: [
                vx as f32 / w as f32,
                vy as f32 / h as f32,
                vw.max(1) as f32 / w as f32,
                vh.max(1) as f32 / h as f32,
            ],
            tex_size: [w as f32, h as f32, 1.0 / w as f32, 1.0 / h as f32],
            sky_col: [
                params.atmo.fog_color.x,
                params.atmo.fog_color.y,
                params.atmo.fog_color.z,
                params.atmo.night_factor,
            ],
            ssr_params: [1.0, SSR_MAX_DEPTH, params.atmo.lightning, 0.0],
        };
        queue.write_buffer(&self.ssr_uniform, 0, bytemuck::bytes_of(&u));

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("post ssr"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.ssr_pipeline);
        pass.set_bind_group(0, &self.targets.ssr_bg, &[]);
        pass.draw(0..3, 0..1);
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

        let extract_bg = if params.ssr_source {
            &self.targets.extract_ssr_bg
        } else {
            &self.targets.extract_bg
        };
        let composite_bg = if params.ssr_source {
            &self.targets.composite_ssr_bg
        } else {
            &self.targets.composite_bg
        };

        if params.bloom {
            run_pass(
                encoder,
                "post extract",
                &self.targets.bloom_a_view,
                &self.extract_pipeline,
                extract_bg,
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
            composite_bg,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atmosphere::AtmosphereSettings;
    use glam::Vec3;

    fn encode_depth16_cpu(linear_depth: f32) -> [u8; 2] {
        let q = ((linear_depth / SSR_MAX_DEPTH).clamp(0.0, 1.0) * 65535.0).round();
        let hi = (q / 256.0).floor() as u8;
        let lo = (q - f32::from(hi) * 256.0) as u8;
        [hi, lo]
    }

    fn decode_depth16_cpu(rg: [u8; 2]) -> f32 {
        let q = f32::from(rg[0]) * 256.0 + f32::from(rg[1]);
        (q / 65535.0) * SSR_MAX_DEPTH
    }

    #[test]
    fn depth16_round_trip_precision() {
        assert_eq!(encode_depth16_cpu(0.0), [0, 0]);
        assert_eq!(encode_depth16_cpu(SSR_MAX_DEPTH), [255, 255]);
        assert!((decode_depth16_cpu([255, 255]) - SSR_MAX_DEPTH).abs() < 1e-4);

        for step in 0..=100 {
            let depth = 4.0 + (SSR_MAX_DEPTH - 4.0) * (step as f32 / 100.0);
            let decoded = decode_depth16_cpu(encode_depth16_cpu(depth));
            assert!(
                (decoded - depth).abs() < 0.1,
                "depth {depth} round-tripped to {decoded}"
            );
        }
    }

    #[test]
    fn inv_view_and_proj_info_reconstruct_world_pos() {
        let cameras = [
            Camera::top_down(Vec3::new(1200.0, 1400.0, 512.0)),
            Camera {
                eye: Vec3::new(1200.0, 1400.0, 480.0),
                yaw: 0.42,
                pitch: 0.35,
                fov_y: 55.0_f32.to_radians(),
            },
        ];
        let world_pts = [
            Vec3::new(1200.0, 1400.0, 128.0),
            Vec3::new(1340.0, 1290.0, 128.0),
            Vec3::new(1110.0, 1510.0, 256.0),
        ];
        let aspect = 16.0 / 9.0;

        for cam in cameras {
            let view = cam.view();
            let proj = cam.projection(aspect);
            let vp = proj * view;
            let inv_view = view.inverse();
            let inv_p00 = 1.0 / proj.x_axis.x;
            let inv_p11 = 1.0 / proj.y_axis.y;

            for p in world_pts {
                let clip = vp * p.extend(1.0);
                let ndc = clip.truncate() / clip.w;
                let linear_depth = clip.w;
                let view_pos = glam::Vec4::new(
                    ndc.x * inv_p00 * linear_depth,
                    ndc.y * inv_p11 * linear_depth,
                    -linear_depth,
                    1.0,
                );
                let reconstructed = (inv_view * view_pos).truncate();
                assert!(
                    (reconstructed - p).length() < 1e-2,
                    "reconstructed {reconstructed} != {p}"
                );
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn ssr_and_post_pipelines_execute_on_headless_gpu() {
        let gpu = match pollster::block_on(crate::Gpu::headless()) {
            Ok(gpu) => gpu,
            Err(crate::GpuError::Adapter(_)) => return,
            Err(e) => panic!("headless GPU: {e}"),
        };
        let size = (64, 64);
        let format = wgpu::TextureFormat::Rgba8Unorm;

        let mut sb = ppc_formats::style::StyleBuilder::new();
        let clut = sb.add_clut([[120, 120, 130, 255]; 256]);
        let sp_clut = sb.add_sprite_clut(clut);
        sb.add_side_tile([1; ppc_formats::style::TILE_AREA], [clut; 4]);
        sb.add_lid_tile([1; ppc_formats::style::TILE_AREA], [clut; 4]);
        sb.add_sprite(
            ppc_formats::style::SpriteCategory::Ped,
            8,
            8,
            sp_clut,
            vec![1; 64],
        )
        .unwrap();
        let style = sb.build_style().unwrap();
        let tables = crate::style_tables::StyleTables::new(&style);

        let mut cmp_b = ppc_formats::cmp::CmpBuilder::new(1);
        cmp_b.set(
            16,
            16,
            0,
            ppc_formats::cmp::Block {
                type_map: 0x0050,
                type_map_ext: 0,
                faces: [1, 1, 1, 1, 1],
            },
        );
        cmp_b.set(
            16,
            16,
            1,
            ppc_formats::cmp::Block {
                type_map: 0x0002, // Road ground type on block above so lid gets PUDDLE flag
                type_map_ext: 0,
                faces: [0, 0, 0, 0, 0],
            },
        );
        // A plate beside it, for the see-through faces' pipelines.
        cmp_b.set(
            17,
            16,
            0,
            ppc_formats::cmp::Block {
                type_map: 0x0080,
                type_map_ext: 0,
                faces: [1, 1, 1, 1, 1],
            },
        );
        let map = ppc_formats::cmp::Cmp::parse(&cmp_b.build()).unwrap();
        let banks = crate::city_mesh::TileBanks {
            side: style.side_tiles,
            lid: style.lid_tiles,
        };
        let mesh = crate::city_mesh::CityMesh::build(&map, banks);
        let animator = crate::style_tables::TileAnimator::new(&style);

        let mut city = crate::city::CityRenderer::new(
            &gpu.device,
            &gpu.queue,
            format,
            &tables,
            animator,
            &mesh,
        );
        let atlas = crate::sprites::SpriteAtlas::new(&style);
        let mut sprites = crate::sprites::SpriteRenderer::new(
            &gpu.device,
            &gpu.queue,
            format,
            &atlas,
            city.palette_view(),
            city.atmosphere_layout(),
        );
        let mut lights = crate::lights::LightRenderer::new(&gpu.device, &gpu.queue, format);
        let mut weather_fx = crate::weather::WeatherRenderer::new(&gpu.device, format);
        let depth = crate::city::DepthTarget::new(&gpu.device, size);
        let post = PostProcessor::new(&gpu.device, format, size);

        let out_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ssr test out"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let mut settings = AtmosphereSettings::enhanced();
        settings.weather = crate::atmosphere::Weather::Storm;
        let cam = Camera::top_down(Vec3::new(16.5 * 64.0, 16.5 * 64.0, 512.0));
        city.prepare(&gpu.queue, &cam, 1.0);
        let atmo = city.prepare_atmosphere(&gpu.queue, &cam, 1.0, &settings, 1.5, &[], &[]);

        let mut batch = crate::sprites::SpriteBatch::default();
        batch.push(crate::sprites::SpriteInstance {
            pos: [16.5 * 64.0, 16.5 * 64.0, 64.0, 0.0],
            rect: atlas.rects[0],
            palette_flags: [0, crate::sprites::FLAG_CAR],
        });
        batch.push(crate::sprites::SpriteInstance {
            pos: [16.5 * 64.0 + 4.0, 16.5 * 64.0 + 4.0, 63.5, 0.0],
            rect: atlas.rects[0],
            palette_flags: [0, crate::sprites::FLAG_SHADOW],
        });
        sprites.prepare(&gpu.device, &gpu.queue, &cam, 1.0, &mut batch);
        lights.prepare(
            &gpu.device,
            &gpu.queue,
            &cam,
            1.0,
            &[crate::lights::LightInstance::point(
                [16.5 * 64.0, 16.5 * 64.0, 80.0],
                96.0,
                [1.0, 0.8, 0.5],
                0.8,
            )],
        );
        weather_fx.prepare(
            &gpu.queue,
            &cam,
            1.0,
            1.5,
            atmo.rain_intensity,
            atmo.wind,
            Vec3::ONE,
        );

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("ssr smoke"),
            });
        {
            let mut pass = crate::city::begin_scene_ssr(
                &mut encoder,
                post.scene_view(),
                post.gbuf_view(),
                &depth,
                wgpu::Color::BLACK,
            );
            city.draw_ssr(&mut pass);
            sprites.draw_ssr(&mut pass, city.atmosphere_bind_group());
            lights.draw_ssr(&mut pass);
        }
        post.render_ssr(
            &gpu.queue,
            &mut encoder,
            post.ssr_view(),
            SsrParams {
                camera: &cam,
                aspect: 1.0,
                viewport: [0, 0, size.0, size.1],
                atmo: &atmo,
                seconds: 1.5,
            },
        );
        {
            let mut pass = crate::city::begin_weather_pass(&mut encoder, post.ssr_view(), &depth);
            weather_fx.draw(&mut pass);
        }
        post.render(
            &gpu.queue,
            &mut encoder,
            &out_view,
            &atmo,
            PostParams {
                bloom: true,
                ssr_source: true,
            },
        );
        gpu.queue.submit([encoder.finish()]);
    }
}
