//! Drawing the city: the mesh from [`crate::city_mesh`], coloured by the
//! tables from [`crate::style_tables`] in `shaders/city.wgsl`.

use glam::Vec3;

use crate::atmosphere::{
    AtmosphereFrame, AtmosphereResources, AtmosphereSettings, LightOccluder, ShaderLight,
};
use crate::camera::{Camera, Frustum};
use crate::city_mesh::{CityMesh, CityVertex, MeshStats};
use crate::style_tables::{ATLAS_WIDTH, StyleTables, TABLE_WIDTH, TileAnimator};

pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;
pub const SHADOW_DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
pub const SSR_GBUF_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
pub const SSR_MAX_DEPTH: f32 = 6144.0;

/// Debug views of the city, chosen in the overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DebugView {
    #[default]
    Normal = 0,
    /// Tint faces by direction: west red, east green, north blue, south yellow.
    Faces = 1,
    /// Tint flat blocks magenta.
    Flat = 2,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    camera: [f32; 4],
    params: [u32; 4],
}

/// What the last frame drew.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DrawStats {
    pub chunks: usize,
    pub draws: usize,
    pub triangles: usize,
}

/// A pipeline each for the solid faces and the see-through ones, whose
/// shader discards.
struct FacePipelines {
    solid: wgpu::RenderPipeline,
    see_through: wgpu::RenderPipeline,
}

/// Index ranges to draw, the solid faces' and the see-through ones'.
#[derive(Debug, Default)]
struct FaceRuns {
    solid: Vec<std::ops::Range<u32>>,
    see_through: Vec<std::ops::Range<u32>>,
}

impl FaceRuns {
    /// The chunks of `chunks` in `frustum`. Neighbours in a row are
    /// contiguous in the index buffer, so they become one draw where no
    /// see-through face lies between.
    fn collect(&mut self, chunks: &[crate::city_mesh::Chunk], frustum: &Frustum) -> DrawStats {
        self.solid.clear();
        self.see_through.clear();
        let mut stats = DrawStats::default();
        for c in chunks {
            if c.index_count == 0 {
                continue;
            }
            let (min, max) = c.bounds();
            if !frustum.intersects_box(Vec3::from(min), Vec3::from(max)) {
                continue;
            }
            stats.chunks += 1;
            stats.triangles += c.index_count as usize / 3;
            for (runs, range) in [
                (&mut self.solid, c.solid()),
                (&mut self.see_through, c.see_through()),
            ] {
                match runs.last_mut() {
                    _ if range.is_empty() => {}
                    Some(last) if last.end == range.start => last.end = range.end,
                    _ => runs.push(range),
                }
            }
        }
        stats.draws = self.solid.len() + self.see_through.len();
        stats
    }

    fn is_empty(&self) -> bool {
        self.solid.is_empty() && self.see_through.is_empty()
    }

    /// Draw them, the solid ones first so they hide what is behind them.
    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, pipelines: &FacePipelines) {
        for (pipeline, runs) in [
            (&pipelines.solid, &self.solid),
            (&pipelines.see_through, &self.see_through),
        ] {
            if runs.is_empty() {
                continue;
            }
            pass.set_pipeline(pipeline);
            for r in runs {
                pass.draw_indexed(r.clone(), 0, 0..1);
            }
        }
    }
}

/// The city's GPU resources and pipeline.
pub struct CityRenderer {
    pipelines: FacePipelines,
    ssr_pipelines: FacePipelines,
    shadow_pipelines: FacePipelines,
    bind_group: wgpu::BindGroup,
    atmosphere: AtmosphereResources,
    globals: wgpu::Buffer,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    anim_texture: wgpu::Texture,
    /// The palettes, shared with the sprite renderer.
    palette_view: wgpu::TextureView,
    animator: TileAnimator,
    mesh_chunks: Vec<crate::city_mesh::Chunk>,
    /// How many vertices and indices of the mesh are in the buffers.
    uploaded: (usize, usize),
    /// Index ranges to draw this frame.
    runs: FaceRuns,
    /// Index ranges visible to the sun shadow camera.
    shadow_runs: FaceRuns,
    pub mesh_stats: MeshStats,
    pub last_draw: DrawStats,
    pub debug_view: DebugView,
}

fn texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    format: wgpu::TextureFormat,
    (width, height): (usize, usize),
    texel_bytes: usize,
    data: &[u8],
) -> wgpu::Texture {
    let size = wgpu::Extent3d {
        width: width as u32,
        height: height as u32,
        depth_or_array_layers: 1,
    };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    write_whole(queue, &tex, data, width * texel_bytes, size);
    tex
}

fn write_whole(
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    data: &[u8],
    bytes_per_row: usize,
    size: wgpu::Extent3d,
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(bytes_per_row as u32),
            rows_per_image: None,
        },
        size,
    );
}

fn texture_entry(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

/// A buffer for `data` with room after it for `spare` more elements, which
/// [`CityRenderer::patch_mesh`] fills.
fn spare_buffer<T: bytemuck::Pod>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    usage: wgpu::BufferUsages,
    data: &[T],
    spare: usize,
) -> wgpu::Buffer {
    let size = std::mem::size_of_val(data) + spare * std::mem::size_of::<T>();
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size as u64,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&buffer, 0, bytemuck::cast_slice(data));
    buffer
}

/// Room for chunks built again ([`CityMesh::rebuild_chunk`]): a quarter
/// more, and at least 4096 more.
fn spare(len: usize) -> usize {
    len / 4 + 4096
}

/// The mesh's vertex and index buffers, with spare room after each.
fn mesh_buffers(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mesh: &CityMesh,
) -> (wgpu::Buffer, wgpu::Buffer) {
    // WebGL2 has no base-vertex draws, so indices are absolute (u32).
    let vertices = spare_buffer(
        device,
        queue,
        "city vertices",
        wgpu::BufferUsages::VERTEX,
        &mesh.vertices,
        spare(mesh.vertices.len()),
    );
    let indices = spare_buffer(
        device,
        queue,
        "city indices",
        wgpu::BufferUsages::INDEX,
        &mesh.indices,
        spare(mesh.indices.len()),
    );
    (vertices, indices)
}

impl CityRenderer {
    pub fn new(
        gpu: &crate::Gpu,
        target_format: wgpu::TextureFormat,
        tables: &StyleTables,
        animator: TileAnimator,
        mesh: &CityMesh,
    ) -> Self {
        let (device, queue) = (&gpu.device, &gpu.queue);
        let atlas = texture(
            device,
            queue,
            "tile atlas",
            wgpu::TextureFormat::R8Uint,
            (ATLAS_WIDTH, tables.atlas_height),
            1,
            &tables.atlas,
        );
        let (pal_texels, pal_rows) = tables.palette_texels();
        let palettes = texture(
            device,
            queue,
            "palettes",
            wgpu::TextureFormat::Rgba8Unorm,
            (ATLAS_WIDTH, pal_rows),
            4,
            &pal_texels,
        );
        let (tp_texels, tp_rows) = tables.tile_palette_texels();
        let tile_palettes = texture(
            device,
            queue,
            "tile palettes",
            wgpu::TextureFormat::Rgba16Uint,
            (TABLE_WIDTH, tp_rows),
            8,
            bytemuck::cast_slice(&tp_texels),
        );
        let anim_texture = texture(
            device,
            queue,
            "tile animation",
            wgpu::TextureFormat::R16Uint,
            (TABLE_WIDTH, animator.rows()),
            2,
            bytemuck::cast_slice(animator.texels()),
        );

        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("city globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let uint = wgpu::TextureSampleType::Uint;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("city"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                texture_entry(1, uint),
                texture_entry(2, wgpu::TextureSampleType::Float { filterable: false }),
                texture_entry(3, uint),
                texture_entry(4, uint),
            ],
        });
        let view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        let (atlas_v, pal_v, anim_v, tp_v) = (
            view(&atlas),
            view(&palettes),
            view(&anim_texture),
            view(&tile_palettes),
        );
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("city"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas_v),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&pal_v),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&anim_v),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&tp_v),
                },
            ],
        });

        let atmosphere = AtmosphereResources::new(gpu);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("city.wgsl"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("shaders/city.wgsl"),
                    "\n",
                    include_str!("shaders/shadow_filter.wgsl")
                )
                .into(),
            ),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("city"),
            bind_group_layouts: &[Some(&layout), Some(&atmosphere.layout)],
            immediate_size: 0,
        });
        let attributes = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint16x4,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint8x4,
                offset: 8,
                shader_location: 1,
            },
        ];
        let vertex_buffer_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<CityVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &attributes,
        };
        let make_city_pipeline =
            |label: &str, entry: &str, targets: &[Option<wgpu::ColorTargetState>]| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[Some(vertex_buffer_layout.clone())],
                    },
                    primitive: wgpu::PrimitiveState {
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        // Faces are wound clockwise as seen from their front.
                        front_face: wgpu::FrontFace::Cw,
                        cull_mode: Some(wgpu::Face::Back),
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: DEPTH_FORMAT,
                        depth_write_enabled: Some(true),
                        depth_compare: Some(wgpu::CompareFunction::Less),
                        stencil: Default::default(),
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
        let targets = [Some(target_format.into())];
        let pipelines = FacePipelines {
            solid: make_city_pipeline("city", "fs_solid", &targets),
            see_through: make_city_pipeline("city (see-through)", "fs_see_through", &targets),
        };
        let ssr_targets = [Some(target_format.into()), Some(SSR_GBUF_FORMAT.into())];
        let ssr_pipelines = FacePipelines {
            solid: make_city_pipeline("city (ssr)", "fs_solid_ssr", &ssr_targets),
            see_through: make_city_pipeline(
                "city (ssr, see-through)",
                "fs_see_through_ssr",
                &ssr_targets,
            ),
        };

        let shadow_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("city_shadow.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/city_shadow.wgsl").into()),
        });
        let shadow_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("city shadow"),
                bind_group_layouts: &[Some(&layout), Some(&atmosphere.shadow_layout)],
                immediate_size: 0,
            });
        let make_shadow_pipeline = |label: &str, vertex: &str, fragment: Option<&str>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&shadow_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shadow_shader,
                    entry_point: Some(vertex),
                    compilation_options: Default::default(),
                    buffers: &[Some(vertex_buffer_layout.clone())],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Cw,
                    cull_mode: Some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: SHADOW_DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: wgpu::DepthBiasState {
                        constant: 2,
                        slope_scale: 2.0,
                        clamp: 0.0,
                    },
                }),
                multisample: Default::default(),
                fragment: fragment.map(|entry| wgpu::FragmentState {
                    module: &shadow_shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let shadow_pipelines = FacePipelines {
            solid: make_shadow_pipeline("city shadow", "vs_solid", None),
            see_through: make_shadow_pipeline(
                "city shadow (see-through)",
                "vs_see_through",
                Some("fs_see_through"),
            ),
        };

        let (vertices, indices) = mesh_buffers(device, queue, mesh);

        CityRenderer {
            pipelines,
            ssr_pipelines,
            shadow_pipelines,
            bind_group,
            atmosphere,
            globals,
            vertices,
            indices,
            anim_texture,
            palette_view: pal_v,
            animator,
            mesh_chunks: mesh.chunks.clone(),
            uploaded: (mesh.vertices.len(), mesh.indices.len()),
            runs: FaceRuns::default(),
            shadow_runs: FaceRuns::default(),
            mesh_stats: mesh.stats,
            last_draw: DrawStats::default(),
            debug_view: DebugView::Normal,
        }
    }

    /// Draw `mesh` from now on: a city built anew.
    pub fn set_mesh(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, mesh: &CityMesh) {
        (self.vertices, self.indices) = mesh_buffers(device, queue, mesh);
        self.mesh_chunks = mesh.chunks.clone();
        self.uploaded = (mesh.vertices.len(), mesh.indices.len());
        self.mesh_stats = mesh.stats;
    }

    /// Draw `mesh`, the mesh drawn so far with chunks built again since
    /// ([`CityMesh::rebuild_chunk`]): only what they added is uploaded.
    /// Says no, changing nothing, when that does not fit in the spare room
    /// (or `mesh` is not the one drawn so far): build the city anew then.
    pub fn patch_mesh(&mut self, queue: &wgpu::Queue, mesh: &CityMesh) -> bool {
        let (v0, i0) = self.uploaded;
        let (v1, i1) = (mesh.vertices.len(), mesh.indices.len());
        let fits = |done: usize, len: usize, buffer: &wgpu::Buffer, size: usize| {
            done <= len && (len * size) as u64 <= buffer.size()
        };
        if !fits(v0, v1, &self.vertices, std::mem::size_of::<CityVertex>())
            || !fits(i0, i1, &self.indices, std::mem::size_of::<u32>())
        {
            return false;
        }
        let at = |n: usize, size: usize| (n * size) as u64;
        queue.write_buffer(
            &self.vertices,
            at(v0, std::mem::size_of::<CityVertex>()),
            bytemuck::cast_slice(&mesh.vertices[v0..]),
        );
        queue.write_buffer(
            &self.indices,
            at(i0, std::mem::size_of::<u32>()),
            bytemuck::cast_slice(&mesh.indices[i0..]),
        );
        self.mesh_chunks = mesh.chunks.clone();
        self.uploaded = (v1, i1);
        true
    }

    /// Advance tile animations to `seconds` of render time.
    pub fn animate(&mut self, queue: &wgpu::Queue, seconds: f64) {
        let frame = (seconds * crate::style_tables::ORIGINAL_FRAME_HZ) as u64;
        if self.animator.set_frame(frame) {
            self.upload_animation(queue);
        }
    }

    /// Show each mission door's frame: `(door, aux tile)` pairs, the doors
    /// numbered as the mesh was built with them.
    pub fn set_doors(
        &mut self,
        queue: &wgpu::Queue,
        doors: impl IntoIterator<Item = (usize, usize)>,
    ) {
        let mut changed = false;
        for (k, aux) in doors {
            changed |= self.animator.set_door(k, aux);
        }
        if changed {
            self.upload_animation(queue);
        }
    }

    fn upload_animation(&self, queue: &wgpu::Queue) {
        let size = self.anim_texture.size();
        write_whole(
            queue,
            &self.anim_texture,
            bytemuck::cast_slice(self.animator.texels()),
            TABLE_WIDTH * 2,
            size,
        );
    }

    /// Upload this frame's camera. Call before [`CityRenderer::draw`].
    pub fn prepare(&mut self, queue: &wgpu::Queue, camera: &Camera, aspect: f32) {
        let vp = camera.view_proj(aspect);
        let g = Globals {
            view_proj: vp.to_cols_array_2d(),
            camera: camera.eye.extend(1.0).to_array(),
            params: [self.debug_view as u32, 0, 0, 0],
        };
        queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));

        self.last_draw = self.runs.collect(&self.mesh_chunks, &Frustum::new(&vp));
    }

    /// Upload the `256×256` city column heightmap for dynamic light occlusion.
    pub fn update_heightmap(&self, queue: &wgpu::Queue, data: &[u8]) {
        self.atmosphere.update_heightmap(queue, data);
    }

    /// Update atmosphere lighting and cull chunks for the sun shadow pass.
    /// Lights that reach nothing in view are left out.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_atmosphere(
        &mut self,
        queue: &wgpu::Queue,
        camera: &Camera,
        aspect: f32,
        settings: &AtmosphereSettings,
        seconds: f64,
        shader_lights: &[ShaderLight],
        occluders: &[LightOccluder],
    ) -> AtmosphereFrame {
        let frame = self.atmosphere.prepare(
            queue,
            camera,
            aspect,
            settings,
            seconds,
            shader_lights,
            occluders,
        );
        if settings.shadows_active() {
            self.shadow_runs
                .collect(&self.mesh_chunks, &self.atmosphere.light_frustum());
        } else {
            self.shadow_runs = FaceRuns::default();
        }
        frame
    }

    /// Run the depth-only sun shadow pass (no-op if shadows are disabled).
    pub fn render_shadow_pass(&self, encoder: &mut wgpu::CommandEncoder) {
        if self.shadow_runs.is_empty() {
            return;
        }
        let mut pass = self.atmosphere.begin_shadow_pass(encoder);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_bind_group(1, &self.atmosphere.shadow_bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        self.shadow_runs.draw(&mut pass, &self.shadow_pipelines);
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_with(pass, &self.pipelines);
    }

    pub fn draw_ssr(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_with(pass, &self.ssr_pipelines);
    }

    fn draw_with(&self, pass: &mut wgpu::RenderPass<'_>, pipelines: &FacePipelines) {
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_bind_group(1, &self.atmosphere.bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        self.runs.draw(pass, pipelines);
    }

    /// The palette texture, for other renderers that colour with it.
    pub fn palette_view(&self) -> &wgpu::TextureView {
        &self.palette_view
    }

    /// The atmosphere bind group layout, shared with [`crate::sprites::SpriteRenderer`].
    pub fn atmosphere_layout(&self) -> &wgpu::BindGroupLayout {
        &self.atmosphere.layout
    }

    /// The atmosphere bind group, shared with [`crate::sprites::SpriteRenderer`].
    pub fn atmosphere_bind_group(&self) -> &wgpu::BindGroup {
        &self.atmosphere.bind_group
    }

    pub fn animations(&self) -> usize {
        self.animator.len()
    }
}

/// A depth buffer sized to a render target.
pub struct DepthTarget {
    view: wgpu::TextureView,
    size: (u32, u32),
}

impl DepthTarget {
    pub fn new(device: &wgpu::Device, (width, height): (u32, u32)) -> Self {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("depth"),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        DepthTarget {
            view: tex.create_view(&wgpu::TextureViewDescriptor::default()),
            size: (width, height),
        }
    }

    /// Recreate if the target changed size.
    pub fn fit(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        if self.size != size {
            *self = DepthTarget::new(device, size);
        }
    }

    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }
}

/// Begin a pass that clears colour and depth.
pub fn begin_scene<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    color: &wgpu::TextureView,
    depth: &DepthTarget,
    clear: wgpu::Color,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("scene"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: color,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(clear),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth.view(),
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Discard,
            }),
            stencil_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(0),
                store: wgpu::StoreOp::Discard,
            }),
        }),
        ..Default::default()
    })
}

/// Begin an MRT scene pass writing colour and an SSR G-buffer (depth, puddle mask, fog visibility),
/// preserving the depth buffer for a subsequent weather pass after SSR.
pub fn begin_scene_ssr<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    color: &wgpu::TextureView,
    gbuf: &wgpu::TextureView,
    depth: &DepthTarget,
    clear: wgpu::Color,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("scene ssr"),
        color_attachments: &[
            Some(wgpu::RenderPassColorAttachment {
                view: color,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear),
                    store: wgpu::StoreOp::Store,
                },
            }),
            Some(wgpu::RenderPassColorAttachment {
                view: gbuf,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 1.0,
                        g: 1.0,
                        b: 0.0,
                        a: 0.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            }),
        ],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth.view(),
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(0),
                store: wgpu::StoreOp::Discard,
            }),
        }),
        ..Default::default()
    })
}

/// Begin the depth-tested weather pass (splashes and rain streaks) over the SSR-composited scene.
pub fn begin_weather_pass<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    color: &wgpu::TextureView,
    depth: &DepthTarget,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("weather"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: color,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth.view(),
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Discard,
            }),
            stencil_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(0),
                store: wgpu::StoreOp::Discard,
            }),
        }),
        ..Default::default()
    })
}
