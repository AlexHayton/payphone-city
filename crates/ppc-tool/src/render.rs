//! `ppc-tool render` and `ppc-tool holecheck`: the city drawn offscreen.
//!
//! The holecheck follows AmiGTA1's `tools/bin/holecheck.sh`: clear the frame
//! to a value nothing draws, render a spread of inland viewpoints, and count
//! what is left. Here the sentinel is alpha 0, which no face writes, so no
//! palette colour can be mistaken for a hole.

use std::path::Path;

use anyhow::{Context, Result};
use ppc_assets::AssetSource;
use ppc_formats::style::Style;
use ppc_render::Gpu;
use ppc_render::atmosphere::{
    AtmosphereSettings, LightOccluder, MAX_SHADER_LIGHTS, ShaderLight, TimeOfDay, Weather,
};
use ppc_render::camera::Camera;
use ppc_render::city::{CityRenderer, DebugView, DepthTarget, begin_scene};
use ppc_render::city_mesh::{BLOCK_PX, CityMesh, DoorFace, TileBanks};
use ppc_render::glam::Vec3;
use ppc_render::offscreen::{OFFSCREEN_FORMAT, Offscreen};
use ppc_render::sprites::{SpriteAtlas, SpriteBatch, SpriteInstance, SpriteRenderer};
use ppc_render::style_tables::{StyleTables, TileAnimator};

/// AmiGTA1's eight inland holecheck positions (blocks), chosen for NYC.
pub const HOLECHECK_POSITIONS: [(f32, f32); 8] = [
    (40.0, 40.0),
    (56.0, 58.0),
    (64.0, 64.0),
    (90.0, 70.0),
    (120.0, 120.0),
    (160.0, 90.0),
    (200.0, 200.0),
    (30.0, 180.0),
];

/// Where the camera is.
#[derive(Debug, Clone, Copy)]
pub struct View {
    /// Block coordinates of the point under the centre of the screen.
    pub at: (f32, f32),
    /// Eye height in blocks above the map's floor.
    pub height: f32,
    /// Degrees from straight down, and heading in degrees.
    pub pitch: f32,
    pub yaw: f32,
}

impl View {
    pub fn camera(&self) -> Camera {
        let px = f32::from(BLOCK_PX);
        let mut c = Camera::top_down(Vec3::new(self.at.0 * px, self.at.1 * px, self.height * px));
        c.pitch = self.pitch.to_radians();
        c.yaw = self.yaw.to_radians();
        c
    }
}

/// A map and style on a headless GPU.
pub struct Scene {
    gpu: Gpu,
    city: CityRenderer,
    sprites: SpriteRenderer,
    batch: SpriteBatch,
    /// Draw the sprites (off for the holecheck, which measures the city).
    pub show_sprites: bool,
    /// Draw with the Enhanced look at its dearest: a storm at night, with
    /// every shader light in use ([`bench_lights`]).
    pub enhanced: bool,
    pub sprite_summary: String,
    target: Offscreen,
    depth: DepthTarget,
    pub style_path: String,
    style: Style,
    atlas: SpriteAtlas,
    /// The city is drawn from a world's map with its mission's doors: the
    /// doors, the mesh drawn, and the map's revision it was built at.
    world_city: Option<(Vec<DoorFace>, CityMesh, u64)>,
}

impl Scene {
    /// Load a map and its style, or `style` instead if given.
    pub fn load(
        src: &dyn AssetSource,
        map_path: &str,
        style: Option<&str>,
        size: (u32, u32),
    ) -> Result<Scene> {
        Scene::load_with(src, map_path, style, size, false)
    }

    /// As [`load`](Self::load), for drawing a simulation: the map's parked
    /// vehicles are left out, because the simulation draws them.
    pub fn load_for_sim(
        src: &dyn AssetSource,
        map_path: &str,
        style: Option<&str>,
        size: (u32, u32),
    ) -> Result<Scene> {
        Scene::load_with(src, map_path, style, size, true)
    }

    fn load_with(
        src: &dyn AssetSource,
        map_path: &str,
        style: Option<&str>,
        size: (u32, u32),
        sim: bool,
    ) -> Result<Scene> {
        let (map, style_path, style) = match style {
            None => {
                let dataset = ppc_assets::level::dataset_for_map(src, map_path);
                ppc_assets::level::load_map(src, map_path, dataset)?
            }
            Some(p) => {
                let map = ppc_formats::cmp::Cmp::parse(&src.read(map_path)?)
                    .with_context(|| format!("parsing {map_path}"))?;
                let style = ppc_formats::style::Style::parse(&src.read(p)?)
                    .with_context(|| format!("parsing {p}"))?;
                (map, p.to_string(), style)
            }
        };
        let gpu = pollster::block_on(Gpu::headless()).context("opening the GPU")?;
        let tables = StyleTables::new(&style);
        let mesh = CityMesh::build(
            &map,
            TileBanks {
                side: style.side_tiles,
                lid: style.lid_tiles,
            },
        );
        let city = CityRenderer::new(
            &gpu.device,
            &gpu.queue,
            OFFSCREEN_FORMAT,
            &tables,
            TileAnimator::new(&style),
            &mesh,
        );
        let atlas = SpriteAtlas::new(&style);
        let sprites = SpriteRenderer::new(
            &gpu.device,
            &gpu.queue,
            OFFSCREEN_FORMAT,
            &atlas,
            city.palette_view(),
            city.atmosphere_layout(),
        );
        let mut batch = SpriteBatch::default();
        let skipped =
            ppc_render::sprites::push_startup_objects(&map, &style, &atlas, &mut batch, |o| {
                !sim || ppc_sim::cars::sim_vehicle(o, &style.cars).is_none()
            });
        let sprite_summary = format!(
            "{} startup objects as sprites ({} without one); sprite atlas 2048x{}",
            batch.len(),
            skipped,
            atlas.height
        );
        let target = Offscreen::new(&gpu.device, size.0, size.1);
        let depth = DepthTarget::new(&gpu.device, size);
        Ok(Scene {
            gpu,
            city,
            sprites,
            batch,
            show_sprites: true,
            enhanced: false,
            sprite_summary,
            target,
            depth,
            style_path,
            style,
            atlas,
            world_city: None,
        })
    }

    /// Draw `world`'s map, which its mission edits (doors, `CHANGE_BLOCK`,
    /// `CHANGE_TYPE`): the first time a world has a mission, the city is
    /// built again from its map with each door on its edge, and again each
    /// time the map is edited. Every time, each door shows its frame.
    pub fn follow_world(&mut self, world: &ppc_sim::world::World) {
        let Some(vm) = &world.mission else {
            return;
        };
        let banks = TileBanks {
            side: self.style.side_tiles,
            lid: self.style.lid_tiles,
        };
        let revision = world.map.revision();
        match &mut self.world_city {
            None => {
                let animator = TileAnimator::with_doors(&self.style, vm.doors.len());
                let faces: Vec<DoorFace> = vm
                    .doors
                    .iter()
                    .enumerate()
                    .filter_map(|(k, d)| {
                        let (x, y, z, north) = d.place.face();
                        Some(DoorFace {
                            x: usize::try_from(x).ok()?,
                            y: usize::try_from(y).ok()?,
                            z: usize::try_from(z).ok()?,
                            north,
                            tile: animator.door_tile(k),
                        })
                    })
                    .collect();
                let mesh = CityMesh::build_with_doors(world.map.cmp(), banks, &faces);
                let tables = StyleTables::new(&self.style);
                self.city = CityRenderer::new(
                    &self.gpu.device,
                    &self.gpu.queue,
                    OFFSCREEN_FORMAT,
                    &tables,
                    animator,
                    &mesh,
                );
                self.world_city = Some((faces, mesh, revision));
            }
            Some((faces, mesh, built)) if *built != revision => {
                let cells = world.map.edited_since(*built).iter();
                let cells = cells.filter_map(|&(x, y)| {
                    Some((usize::try_from(x).ok()?, usize::try_from(y).ok()?))
                });
                mesh.rebuild_blocks(world.map.cmp(), banks, faces, cells);
                if revision < *built || !self.city.patch_mesh(&self.gpu.queue, mesh) {
                    *mesh = CityMesh::build_with_doors(world.map.cmp(), banks, faces);
                    self.city.set_mesh(&self.gpu.device, &self.gpu.queue, mesh);
                }
                *built = revision;
            }
            Some(_) => {}
        }
        let frames = vm.doors.iter().enumerate();
        self.city.set_doors(
            &self.gpu.queue,
            frames.map(|(k, d)| (k, usize::from(d.first) + usize::from(d.frame))),
        );
    }

    pub fn mesh_summary(&self) -> String {
        let s = &self.city.mesh_stats;
        format!(
            "{} blocks ({} flat, {} sloped) -> {} faces ({} lids); skipped {} door faces, {} bad tiles, {} empty slope faces",
            s.blocks,
            s.flat_blocks,
            s.sloped_blocks,
            s.faces,
            s.lids,
            s.door_faces,
            s.bad_tiles,
            s.degenerate
        )
    }

    /// Render one view; returns RGBA rows. Holes have alpha 0.
    pub fn render(&mut self, view: &View, debug: DebugView, seconds: f64) -> Vec<u8> {
        self.render_with(view, debug, seconds, &[])
    }

    /// Render with `extra` sprites besides the map's own.
    pub fn render_with(
        &mut self,
        view: &View,
        debug: DebugView,
        seconds: f64,
        extra: &[SpriteInstance],
    ) -> Vec<u8> {
        self.draw(view, debug, seconds, extra);
        self.target.read(&self.gpu)
    }

    /// Draw `view` at least `frames` times and return the median
    /// milliseconds a frame took. It waits for the GPU only after each
    /// batch: waiting after every frame lets it idle and slow its clock,
    /// which hides small differences.
    pub fn time_frames(&mut self, view: &View, seconds: f64, frames: usize) -> Result<f64> {
        const BATCH: usize = 20;
        const WARM_UP: usize = 5;
        let mut took = Vec::new();
        for i in 0..WARM_UP + frames.div_ceil(BATCH).max(1) {
            let start = std::time::Instant::now();
            for _ in 0..BATCH {
                self.draw(view, DebugView::Normal, seconds, &[]);
            }
            self.gpu
                .device
                .poll(ppc_render::wgpu::PollType::wait_indefinitely())
                .context("waiting for the GPU")?;
            if i >= WARM_UP {
                took.push(start.elapsed().as_secs_f64() * 1e3 / BATCH as f64);
            }
        }
        took.sort_by(f64::total_cmp);
        Ok(took[took.len() / 2])
    }

    fn draw(&mut self, view: &View, debug: DebugView, seconds: f64, extra: &[SpriteInstance]) {
        let aspect = self.target.width as f32 / self.target.height as f32;
        self.city.debug_view = debug;
        self.city.animate(&self.gpu.queue, seconds);
        let camera = view.camera();
        self.city.prepare(&self.gpu.queue, &camera, aspect);
        if self.enhanced {
            let (lights, occluders) = bench_lights(view);
            self.city.prepare_atmosphere(
                &self.gpu.queue,
                &camera,
                aspect,
                &AtmosphereSettings {
                    time_of_day: TimeOfDay::Night,
                    weather: Weather::Storm,
                    ..AtmosphereSettings::enhanced()
                },
                seconds,
                &lights,
                &occluders,
            );
        }
        if self.show_sprites {
            let mut batch = self.batch.clone();
            for &s in extra {
                batch.push(s);
            }
            self.sprites.prepare(
                &self.gpu.device,
                &self.gpu.queue,
                &camera,
                aspect,
                &mut batch,
            );
        }
        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu_label("render"));
        if self.enhanced {
            self.city.render_shadow_pass(&mut encoder);
        }
        {
            let mut pass = begin_scene(
                &mut encoder,
                self.target.view(),
                &self.depth,
                ppc_render::wgpu::Color::TRANSPARENT,
            );
            self.city.draw(&mut pass);
            if self.show_sprites {
                self.sprites
                    .draw(&mut pass, self.city.atmosphere_bind_group());
            }
        }
        self.gpu.queue.submit([encoder.finish()]);
    }

    /// A ped sprite: `frame` within the ped category, dressed in GRY remap
    /// table `table` (0 for its own colours), at a simulation position,
    /// drawn at a simulation angle.
    pub fn ped_sprite(
        &self,
        frame: u16,
        table: u8,
        pos16: [i32; 3],
        draw_angle: i32,
    ) -> Option<SpriteInstance> {
        ppc_render::sprites::ped_sprite(
            &self.style,
            &self.atlas,
            frame,
            table,
            ppc_render::sprites::from_sim(pos16),
            ppc_render::sprites::sim_angle(draw_angle),
        )
    }

    /// Frame `frame` of map object `object`'s sprite at a simulation
    /// position, drawn at a simulation angle.
    pub fn object_sprite(
        &self,
        object: usize,
        frame: usize,
        pos16: [i32; 3],
        draw_angle: i32,
    ) -> Option<SpriteInstance> {
        ppc_render::sprites::object_sprite(
            &self.style,
            &self.atlas,
            object,
            frame,
            ppc_render::sprites::from_sim(pos16),
            ppc_render::sprites::sim_angle(draw_angle),
        )
    }

    /// The mission arrow at a simulation position, turned to `angle`
    /// (GTA8.EXE's 1024 steps, counter-clockwise).
    pub fn arrow_sprite(&self, pos16: [i32; 3], angle: i32) -> Option<SpriteInstance> {
        ppc_render::sprites::arrow_sprite(
            &self.style,
            &self.atlas,
            ppc_render::sprites::from_sim(pos16),
            angle,
        )
    }

    /// One chevron of the garage guide at a simulation position, turned
    /// `angle` (1024 a turn, counter-clockwise from north).
    pub fn guide_sprite(&self, pos16: [i32; 3], angle: i32) -> Option<SpriteInstance> {
        let at = ppc_render::sprites::from_sim(pos16);
        Some(ppc_render::sprites::unlit(
            ppc_render::sprites::guide_sprite(&self.atlas, at, angle),
        ))
    }

    /// [`Self::arrow_sprite`] in player 2's colours: the mission's red arrow.
    pub fn red_arrow_sprite(&self, pos16: [i32; 3], angle: i32) -> Option<SpriteInstance> {
        ppc_render::sprites::arrow_sprite_in(
            &self.style,
            &self.atlas,
            ppc_render::sprites::from_sim(pos16),
            angle,
            ppc_sim::mission::vm::RED_ARROW_TABLE,
        )
    }

    /// A drop-off the mission script put down: object `object`, turned
    /// `turn` (1024 a turn) as a phone is.
    pub fn drop_sprite(&self, object: usize, pos16: [i32; 3], turn: i32) -> Option<SpriteInstance> {
        use ppc_render::sprites::{draw_angle, script_heading};
        ppc_render::sprites::object_sprite(
            &self.style,
            &self.atlas,
            object,
            0,
            ppc_render::sprites::from_sim(pos16),
            draw_angle(script_heading(turn)),
        )
    }

    /// An `OBJECT` declaration placed when the section loaded: exact original
    /// pixels `at` with inverted `z` and 1024-step `turn`.
    pub fn mission_object_sprite(
        &self,
        object: i32,
        at: [i32; 3],
        turn: i32,
    ) -> Option<SpriteInstance> {
        ppc_render::sprites::mission_object_sprite(&self.style, &self.atlas, object, at, turn)
    }

    /// A payphone the mission script made (object 0x28), in frame `frame`,
    /// on block `block` (x, y and the layer it stands on), turned `turn`
    /// as the app draws it.
    pub fn phone_sprite(&self, frame: usize, pos16: [i32; 3], turn: i32) -> Option<SpriteInstance> {
        use ppc_render::sprites::{draw_angle, script_heading};
        ppc_render::sprites::object_sprite(
            &self.style,
            &self.atlas,
            0x28,
            frame,
            ppc_render::sprites::from_sim(pos16),
            draw_angle(script_heading(turn)),
        )
    }

    /// Sprite `n` of the explosion category at a simulation position.
    pub fn blast_sprite(&self, n: usize, pos16: [i32; 3]) -> Option<SpriteInstance> {
        let sprite = self
            .style
            .sprite_index(ppc_formats::style::SpriteCategory::Ex, n)?;
        ppc_render::sprites::own_sprite(
            &self.style,
            &self.atlas,
            sprite,
            ppc_render::sprites::from_sim(pos16),
            0.0,
        )
    }

    /// Sprite `n` of the style's traffic lights at a simulation position,
    /// drawn at a simulation angle.
    pub fn lamp_sprite(
        &self,
        n: usize,
        pos16: [i32; 3],
        draw_angle: i32,
    ) -> Option<SpriteInstance> {
        let sprite = self
            .style
            .sprite_index(ppc_formats::style::SpriteCategory::TrafficLight, n)?;
        ppc_render::sprites::own_sprite(
            &self.style,
            &self.atlas,
            sprite,
            ppc_render::sprites::from_sim(pos16),
            ppc_render::sprites::sim_angle(draw_angle),
        )
    }

    /// A burnt-out wreck sprite for car record `car` at a simulation position and angle.
    pub fn wreck_sprite(
        &self,
        car: usize,
        pos16: [i32; 3],
        draw_angle: i32,
    ) -> Option<SpriteInstance> {
        let vtype = self.style.cars.get(car)?.vtype;
        let sprite = ppc_render::sprites::wreck_sprite(&self.style, vtype)?;
        ppc_render::sprites::own_sprite(
            &self.style,
            &self.atlas,
            sprite,
            ppc_render::sprites::from_sim(pos16),
            ppc_render::sprites::sim_angle(draw_angle),
        )
    }

    /// A vehicle from the simulation with its deltas, as
    /// [`ppc_render::sprites::push_car`], at a simulation position and angle.
    pub fn push_car(
        &self,
        out: &mut Vec<SpriteInstance>,
        car: usize,
        remap: u8,
        pos16: [i32; 3],
        draw_angle: i32,
        deltas: u32,
    ) {
        ppc_render::sprites::push_car(
            out,
            &self.style,
            &self.atlas,
            car,
            remap,
            ppc_render::sprites::from_sim(pos16),
            ppc_render::sprites::sim_angle(draw_angle),
            deltas,
        );
    }
    /// A train carriage from the simulation, at height `z` (16.16).
    pub fn push_carriage(
        &self,
        out: &mut Vec<SpriteInstance>,
        c: &ppc_sim::trains::Carriage,
        z: i32,
    ) {
        use ppc_render::sprites::{from_sim, sim_angle};
        let xy = |p: (i64, i64)| {
            let r = from_sim([p.0 as i32, p.1 as i32, 0]);
            [r[0], r[1]]
        };
        ppc_render::sprites::push_carriage(
            out,
            &self.style,
            &self.atlas,
            xy(c.body),
            xy(c.front),
            xy(c.back),
            from_sim([0, 0, z])[2],
            sim_angle(c.angle + 128),
            c.first,
            c.last,
        );
    }

    pub fn last_draw(&self) -> ppc_render::city::DrawStats {
        self.city.last_draw
    }

    pub fn size(&self) -> (u32, u32) {
        (self.target.width, self.target.height)
    }
}

/// A fixed grid of street lamps and headlights around the view, as many as
/// the shaders take, with something in the headlights' way: the same work
/// every time, to compare pictures and timings.
fn bench_lights(view: &View) -> (Vec<ShaderLight>, Vec<LightOccluder>) {
    const COLUMNS: usize = 6;
    let px = f32::from(BLOCK_PX);
    let mut occluders = Vec::new();
    let lights = (0..MAX_SHADER_LIGHTS)
        .map(|i| {
            let (cx, cy) = ((i % COLUMNS) as f32, (i / COLUMNS) as f32);
            let x = (view.at.0 + (cx - 2.5) * 2.5) * px;
            let y = (view.at.1 + (cy - 1.5) * 2.5) * px;
            let ground = 2.0 * px;
            if i % 2 == 0 {
                return ShaderLight::point([x, y, ground + 48.0], 150.0, [1.0, 0.70, 0.30], 0.52);
            }
            occluders.push(LightOccluder {
                pos: [x + 60.0, y, ground],
                radius: 7.5,
            });
            ShaderLight::spot(
                [x, y, ground + 16.0],
                195.0,
                [1.0, 0.94, 0.78],
                2.10,
                [1.0, 0.0],
                0.72,
                0.16,
            )
        })
        .collect();
    (lights, occluders)
}

fn wgpu_label(label: &str) -> ppc_render::wgpu::CommandEncoderDescriptor<'_> {
    ppc_render::wgpu::CommandEncoderDescriptor { label: Some(label) }
}

/// Pixels nothing was drawn on.
pub fn holes(rgba: &[u8]) -> usize {
    rgba.as_chunks::<4>().0.iter().filter(|p| p[3] == 0).count()
}

/// Write RGBA as a PNG, showing holes as magenta.
pub fn write_png(path: &Path, (w, h): (u32, u32), rgba: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| {
            if p[3] == 0 {
                [255, 0, 255]
            } else {
                [p[0], p[1], p[2]]
            }
        })
        .collect();
    let file =
        std::fs::File::create(path).with_context(|| format!("creating {}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&rgb)?;
    Ok(())
}
