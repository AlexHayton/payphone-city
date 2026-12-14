//! A loaded level on the GPU: the city, the sprites, and what the inspector
//! needs to describe a block.

use crate::shadows::{Caster, History};
use ppc_assets::level::Level;
use ppc_formats::cmp::{Face, MAP_DIM, MAP_LAYERS};
use ppc_formats::style::SpriteCategory;
use ppc_render::atmosphere::{
    AtmosphereFrame, AtmosphereSettings, LightOccluder, MAX_OCCLUDERS, MAX_SHADER_LIGHTS,
    ShaderLight,
};
use ppc_render::camera::Camera;
use ppc_render::city::{CityRenderer, DebugView, DepthTarget};
use ppc_render::city_mesh::{BLOCK_PX, CityMesh, DoorFace, TileBanks};
use ppc_render::foliage::{FoliageRenderer, GrassCar};
use ppc_render::hud::{HUD_VIRTUAL_H, HudBatch, HudFilter, HudFonts, HudRenderer};
use ppc_render::lights::{LightInstance, LightRenderer, build_heightmap};
use ppc_render::post::{PostParams, PostProcessor, SsrParams};
use ppc_render::sprites::{
    SpriteAtlas, SpriteBatch, SpriteInstance, SpriteRenderer, own_sprite, push_startup_objects,
    shadow_of, unlit,
};
use ppc_render::style_tables::{StyleTables, TileAnimator};
use ppc_render::weather::{SplashCar, WeatherRenderer};
use ppc_render::{Gpu, wgpu};

pub struct Scene {
    pub level: Level,
    pub city: CityRenderer,
    pub atmosphere: AtmosphereSettings,
    last_atmo: AtmosphereFrame,
    shadow_history: History,
    sprites: SpriteRenderer,
    lights: LightRenderer,
    weather_fx: WeatherRenderer,
    /// Leaves and grass kicked up by cars driving fast across fields.
    foliage_fx: FoliageRenderer,
    post: PostProcessor,
    /// Screen-space reflections were drawn in the last frame.
    ssr_drawn: bool,
    /// Pre-scanned streetlight positions along pavement/road edges.
    streetlights: Vec<[f32; 3]>,
    /// Streetlights within camera range this frame (for fast dynamic ped/car shadow projection).
    nearby_streetlights: Vec<[f32; 2]>,
    /// Active car headlight beams `(origin_xy, fwd_dir)` this frame (for casting ped/car shadows).
    active_headlights: Vec<([f32; 2], [f32; 2])>,
    /// This frame's additive light splats.
    light_splats: Vec<LightInstance>,
    /// This frame's closest shader point lights (up to 24).
    shader_lights: Vec<ShaderLight>,
    /// Nearby peds, vehicles & street props casting shadows inside car headlight beams.
    light_occluders: Vec<LightOccluder>,
    /// Nearby moving cars on paved streets (for dynamic wet-road puddle splashes).
    splash_cars: Vec<SplashCar>,
    /// Nearby cars on grassy fields (for kicked-up leaves and grass).
    grass_cars: Vec<GrassCar>,
    /// Pre-scanned static street props (bins, barrels, bollards, hydrants, etc.)
    /// that cast shadows inside car headlights.
    static_occluders: Vec<LightOccluder>,
    atlas: SpriteAtlas,
    /// The map's startup objects, drawn every frame. The simulation will
    /// own these once it spawns objects (M4 and on).
    statics: SpriteBatch,
    /// Tree canopies (`kind 26..=28`) paired with their ground `z` for dynamic shadows.
    canopy_statics: Vec<(SpriteInstance, f32)>,
    /// This frame's sprites: the statics plus what moves.
    batch: SpriteBatch,
    depth: DepthTarget,
    hud_fonts: HudFonts,
    pub hud_renderer: HudRenderer,
    hud_batch: HudBatch,
    /// Pre-built top-down satellite image of this city, staged during load.
    pub map_image: Option<egui::ColorImage>,
    /// The city mesh drawn, and what it is built from, to build it again
    /// where a mission edits the map: the tile banks, the doors, and the
    /// map's revision.
    mesh: CityMesh,
    banks: TileBanks,
    door_faces: Vec<DoorFace>,
    map_revision: u64,
}

impl Scene {
    /// The city is drawn from the world's map, which the mission has
    /// already edited for its doors, with each door on its edge.
    pub fn new(
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        level: Level,
        world: &ppc_sim::world::World,
        hud_fonts: HudFonts,
        hud_filter: HudFilter,
    ) -> Self {
        let tables = StyleTables::new(&level.style);
        let doors = world.mission.as_ref().map_or(&[][..], |vm| &vm.doors[..]);
        let animator = TileAnimator::with_doors(&level.style, doors.len());
        let faces: Vec<DoorFace> = doors
            .iter()
            .enumerate()
            .filter_map(|(k, d)| {
                let (x, y, z, north) = d.place.face();
                let at = |v: i32, n: usize| usize::try_from(v).ok().filter(|&v| v < n);
                Some(DoorFace {
                    x: at(x, MAP_DIM)?,
                    y: at(y, MAP_DIM)?,
                    z: at(z, MAP_LAYERS)?,
                    north,
                    tile: animator.door_tile(k),
                })
            })
            .collect();
        let banks = TileBanks {
            side: level.style.side_tiles,
            lid: level.style.lid_tiles,
        };
        let mesh = CityMesh::build_with_doors(world.map.cmp(), banks, &faces);
        log::info!(
            "{}: {} faces from {} blocks; {} tile animations",
            level.files.map,
            mesh.stats.faces,
            mesh.stats.blocks,
            level.style.animations.len()
        );
        let city = CityRenderer::new(gpu, format, &tables, animator, &mesh);
        let atlas = SpriteAtlas::new(&level.style);
        let sprites = SpriteRenderer::new(
            &gpu.device,
            &gpu.queue,
            format,
            &atlas,
            city.palette_view(),
            city.atmosphere_layout(),
        );
        let lights = LightRenderer::new(&gpu.device, &gpu.queue, format);
        let heightmap = build_heightmap(world.map.cmp());
        lights.update_heightmap(&gpu.queue, &heightmap);
        city.update_heightmap(&gpu.queue, &heightmap);
        let weather_fx = WeatherRenderer::new(&gpu.device, format);
        let foliage_fx = FoliageRenderer::new(&gpu.device, format);
        let post = PostProcessor::new(&gpu.device, format, size);
        let streetlights = scan_streetlights(&world.map);
        log::info!(
            "{}: {} kerb streetlights placed",
            level.files.map,
            streetlights.len()
        );
        let mut statics = SpriteBatch::default();
        let skipped = push_startup_objects(&level.map, &level.style, &atlas, &mut statics, |o| {
            // The simulation owns the parked vehicles, cones, barricades, benches, barrels, bins, hydrants, and crates and draws them itself.
            ppc_sim::cars::sim_vehicle(o, &level.style.cars).is_none()
                && !ppc_sim::cones::is_cone(o)
                && !ppc_sim::barricades::is_barricade(o)
                && !ppc_sim::benches::is_bench(o)
                && !ppc_sim::barrels::is_barrel(o)
                && !ppc_sim::bins::is_bin(o)
                && !ppc_sim::hydrants::is_hydrant(o)
                && !ppc_sim::boxes::is_crate(o)
        });
        if skipped > 0 {
            log::warn!("{skipped} startup objects have no sprite");
        }
        let mut canopy_statics = Vec::new();
        let mut static_occluders = Vec::new();
        for o in &level.map.objects {
            if o.remap >= 128
                || ppc_sim::cars::sim_vehicle(o, &level.style.cars).is_some()
                || ppc_sim::cones::is_cone(o)
                || ppc_sim::barricades::is_barricade(o)
                || ppc_sim::benches::is_bench(o)
                || ppc_sim::barrels::is_barrel(o)
                || ppc_sim::bins::is_bin(o)
                || ppc_sim::hydrants::is_hydrant(o)
                || ppc_sim::boxes::is_crate(o)
            {
                continue;
            }
            let Some(info) = level.style.objects.get(o.kind as usize) else {
                continue;
            };
            if matches!(o.kind, 26..=28)
                && let Some(sprite) = level.style.object_sprite(info)
                && let Some(&rect) = atlas.rects.get(sprite)
            {
                let ground_z = ppc_render::sprites::startup_height(o.z);
                canopy_statics.push((
                    SpriteInstance {
                        pos: [
                            f32::from(o.x),
                            f32::from(o.y),
                            ground_z,
                            ppc_render::sprites::draw_angle(ppc_render::sprites::startup_heading(
                                o.rotation,
                            )),
                        ],
                        rect,
                        palette_flags: [0, ppc_render::sprites::FLAG_SHADOW],
                    },
                    ground_z,
                ));
            } else if matches!(info.status, 0 | 2 | 8) && info.width > 0 && info.height > 0 {
                // Solid/smashable/scenery street props: bins, barrels, hydrants, bollards, etc.
                let radius = (info.width.min(info.height) as f32 * 0.42).clamp(4.5, 11.5);
                static_occluders.push(LightOccluder {
                    pos: [
                        f32::from(o.x),
                        f32::from(o.y),
                        ppc_render::sprites::startup_height(o.z),
                    ],
                    radius,
                });
            }
        }
        let mut atmosphere = AtmosphereSettings::enhanced();
        if let Ok(d) = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH) {
            atmosphere.weather_seed = d.as_nanos() as u64 ^ (d.as_secs().rotate_left(29));
        }
        let last_atmo = AtmosphereFrame::evaluate(&atmosphere, 0.0);
        let hud_renderer = HudRenderer::new(
            &gpu.device,
            &gpu.queue,
            format,
            &level.style,
            &hud_fonts,
            hud_filter,
        );
        let map_image = Some(crate::map_view::generate_city_image(
            &level.map,
            &level.style,
            &tables,
        ));
        Scene {
            level,
            city,
            atmosphere,
            last_atmo,
            shadow_history: History::default(),
            sprites,
            lights,
            weather_fx,
            foliage_fx,
            post,
            ssr_drawn: false,
            streetlights,
            nearby_streetlights: Vec::new(),
            active_headlights: Vec::new(),
            light_splats: Vec::new(),
            shader_lights: Vec::new(),
            light_occluders: Vec::new(),
            splash_cars: Vec::new(),
            grass_cars: Vec::new(),
            static_occluders,
            atlas,
            statics,
            canopy_statics,
            batch: SpriteBatch::default(),
            depth: DepthTarget::new(&gpu.device, size),
            hud_fonts,
            hud_renderer,
            hud_batch: HudBatch::default(),
            map_image,
            mesh,
            banks,
            door_faces: faces,
            map_revision: world.map.revision(),
        }
    }

    /// Whether the last frame drew screen-space reflections.
    pub fn ssr_drawn(&self) -> bool {
        self.ssr_drawn
    }

    pub fn set_hud_filter(&mut self, gpu: &Gpu, filter: HudFilter) {
        self.hud_renderer.set_filter(
            &gpu.device,
            &gpu.queue,
            &self.level.style,
            &self.hud_fonts,
            filter,
        );
    }

    /// A ped sprite: `frame` within the style's ped category, at `pos` (map
    /// pixels), turned `angle` radians clockwise.
    pub fn ped_sprite(&self, frame: u16, pos: [f32; 3], angle: f32) -> Option<SpriteInstance> {
        let style = &self.level.style;
        let sprite = style.sprite_index(SpriteCategory::Ped, usize::from(frame))?;
        own_sprite(style, &self.atlas, sprite, pos, angle)
    }

    /// The simulation's sprites this frame: the traffic lights, the crowd
    /// (first, so a car at the same height is drawn over a body), standing
    /// cars, the player's car (dents, door, fire) and the player.
    pub fn game_sprites(&mut self, game: &crate::game::Game) -> Vec<SpriteInstance> {
        use ppc_render::sprites::{from_sim, object_sprite, ped_sprite, push_car, sim_angle};
        use ppc_sim::weapons::{self, Kind};
        let world = &game.world;
        let frame = game.frame();
        let style = &self.level.style;
        let shadows = self.atmosphere.shadows_active();
        let mut history = std::mem::take(&mut self.shadow_history);
        let mut cast = |out: &mut Vec<SpriteInstance>, id, body, pos: [f32; 3], height| {
            let target = self.entity_shadow_offset(pos, height);
            let offset = history.smooth(id, pos, target);
            let z = pos[2] - 0.5;
            out.push(shadow_of(body, offset, z));
            out.push(ppc_render::sprites::contact_shadow(body, z));
        };
        let mut out = Vec::with_capacity(world.traffic.n * 2 + world.peds.p.len() * 2 + 64);
        // The traffic lights: on the pavement corners (classic) or elevated overhead mast-arm gantries (Windy City).
        for lamp in game.lamps() {
            if let Some(sprite) = style.sprite_index(
                SpriteCategory::TrafficLight,
                lamp.sprite_offset + lamp.light.sprite(),
            ) {
                out.extend(own_sprite(style, &self.atlas, sprite, lamp.pos, lamp.angle));
            }
        }
        // Where bullets stopped, on the ground under everybody.
        let ground = |x: i64, y: i64, layer: i32, lift: i32| {
            let z = world.map.ground_z(x as i32, y as i32, layer);
            from_sim([x as i32, y as i32, z + (lift << 16)])
        };
        for sp in world.weapons.splats.iter().filter(|s| s.ticks > 0) {
            let pos = ground(sp.x, sp.y, sp.layer, 0);
            out.extend(object_sprite(style, &self.atlas, OBJ_SPLAT, 0, pos, 0.0));
        }
        for m in world.marks.ground_sprites() {
            let pos = ground(m.x, m.y, m.layer, 0);
            out.extend(object_sprite(
                style,
                &self.atlas,
                m.object,
                m.frame,
                pos,
                sim_angle(m.angle + 128),
            ));
        }
        for p in &world.pickups.p {
            use ppc_sim::pickups::{OBJ_CRATE, PickupState, item_object};
            match p.state {
                PickupState::Gone => {}
                PickupState::Crate => {
                    let pos = ground(p.x, p.y, p.layer, 0);
                    if let Some(inst) = object_sprite(style, &self.atlas, OBJ_CRATE, 0, pos, 0.0) {
                        if shadows {
                            out.push(shadow_of(
                                inst,
                                self.entity_shadow_offset(pos, 4.5),
                                pos[2] - 0.5,
                            ));
                        }
                        out.push(inst);
                    }
                }
                PickupState::Open | PickupState::Loose => {
                    let pos = ground(p.x, p.y, p.layer, 0);
                    if let Some(obj) = item_object(p.kind) {
                        out.extend(object_sprite(style, &self.atlas, obj, 0, pos, 0.0));
                    }
                }
            }
        }
        // The phones the mission script made (object 0x28), each in the
        // frame its MPHONE set: still, or rocking while it rings.
        if let Some(vm) = &world.mission {
            use ppc_render::sprites::{draw_angle, script_heading};
            for p in &vm.phones {
                let [bx, by, bz] = p.block;
                use ppc_sim::ppc_fixed::fx::block_centre;
                let (x, y) = (block_centre(bx), block_centre(by));
                let layer = world.map.stand_layer(bx, by).unwrap_or(bz);
                let pos = ground(i64::from(x), i64::from(y), layer, 0);
                let turn = draw_angle(script_heading(p.turn));
                out.extend(object_sprite(
                    style,
                    &self.atlas,
                    OBJ_PHONE,
                    usize::from(p.frame),
                    pos,
                    turn,
                ));
            }
            // The drop-offs DROP_ON put down: their FUTURE's object, in the
            // original's pixels (twice ours).
            for o in vm.drops.iter().filter(|o| !o.gone) {
                let [x, y, z] = o.at;
                let layer = world.map.stand_layer(x >> 6, y >> 6).unwrap_or(z >> 6);
                let pos = ground(i64::from(x) << 15, i64::from(y) << 15, layer, 0);
                let turn = draw_angle(script_heading(o.turn));
                out.extend(object_sprite(
                    style,
                    &self.atlas,
                    o.object.max(0) as usize,
                    0,
                    pos,
                    turn,
                ));
            }
            // The OBJECT declarations placed at section load, at exact
            // original-pixel coordinates and inverted z.
            for o in vm.objects.iter().filter(|o| !o.gone) {
                out.extend(ppc_render::sprites::mission_object_sprite(
                    style,
                    &self.atlas,
                    o.object,
                    o.at,
                    o.turn,
                ));
            }
        }
        // The mission arrow (GTA8.EXE's object at 0x3e7428, drawn over
        // everything by 0xf6cc0). It keeps the offset the simulation gave it
        // from the player, so it moves with him as drawn between game frames.
        if let Some(arrow) = world.mission.as_ref().and_then(|vm| vm.arrow)
            && let Some((ax, ay, angle)) = arrow.at
            && let Some(him) = frame.player.map(|p| p.0).or(frame.car.map(|c| c.0))
        {
            let (dx, dy) = (ax.wrapping_sub(arrow.from.0), ay.wrapping_sub(arrow.from.1));
            let [x, y, z] = him.pos.to_array();
            // The original's pixels are the renderer's.
            let pos = [x + dx as f32 / 65536.0, y + dy as f32 / 65536.0, z + 1.0];
            out.extend(
                ppc_render::sprites::arrow_sprite(style, &self.atlas, pos, angle).map(unlit),
            );
        }
        // The red arrow (RED_ARROW), placed as the first one is and drawn
        // in player 2's colours.
        if let Some(arrow) = world.mission.as_ref().and_then(|vm| vm.red_arrow)
            && let Some((ax, ay, angle)) = arrow.at
            && let Some(him) = frame.player.map(|p| p.0).or(frame.car.map(|c| c.0))
        {
            let (dx, dy) = (ax.wrapping_sub(arrow.from.0), ay.wrapping_sub(arrow.from.1));
            let [x, y, z] = him.pos.to_array();
            let pos = [x + dx as f32 / 65536.0, y + dy as f32 / 65536.0, z + 1.0];
            out.extend(
                ppc_render::sprites::arrow_sprite_in(
                    style,
                    &self.atlas,
                    pos,
                    angle,
                    ppc_sim::mission::vm::RED_ARROW_TABLE,
                )
                .map(unlit),
            );
        }
        // The guide painted on the road up to an open garage, while he drives
        // towards it: amber chevrons pointing at the door, half a block apart,
        // one of them dark in turn so the row runs in. Ours, not the original's.
        if world.doing == ppc_sim::world::Doing::Driving
            && let (Some(d), Some(vm)) = (world.driven.as_ref(), world.mission.as_ref())
            && let Some(g) = vm.garage_guide(d.veh.ox, d.veh.oy, d.layer)
        {
            use ppc_sim::mission::vm::{GARAGE_GUIDE_COUNT as N, GARAGE_GUIDE_GAP as GAP};
            let dark = N - 1 - i64::from(world.tick / 10) % N;
            for k in (0..N).filter(|&k| k != dark) {
                let step = (GAP * (k + 1)) << 16;
                let (x, y) = (
                    g.at.0 + i64::from(g.out.0) * step,
                    g.at.1 + i64::from(g.out.1) * step,
                );
                let pos = ground(x, y, d.layer, 0);
                out.push(unlit(ppc_render::sprites::guide_sprite(
                    &self.atlas,
                    [pos[0], pos[1], pos[2] + 1.0],
                    g.turn,
                )));
            }
        }
        for s in &world.pickups.smashes {
            if let Some(frame) = s.frame() {
                let pos = ground(s.x, s.y, s.layer, 0);
                out.extend(object_sprite(
                    style,
                    &self.atlas,
                    ppc_sim::pickups::OBJ_CRATE_OPEN,
                    frame,
                    pos,
                    0.0,
                ));
            }
        }
        for cone in &world.cones.c {
            let pos = ground(cone.x, cone.y, cone.layer, 0);
            if let Some(inst) = object_sprite(
                style,
                &self.atlas,
                usize::from(ppc_sim::cones::OBJ_CONE),
                cone.frame(),
                pos,
                sim_angle(cone.angle + 128),
            ) {
                if shadows && !cone.knocked {
                    out.push(shadow_of(
                        inst,
                        self.entity_shadow_offset(pos, 3.0),
                        pos[2] - 0.5,
                    ));
                }
                out.push(inst);
            }
        }
        for bar in &world.barricades.b {
            let pos = ground(bar.x, bar.y, bar.layer, 0);
            if let Some(inst) = object_sprite(
                style,
                &self.atlas,
                usize::from(bar.kind),
                bar.frame(),
                pos,
                sim_angle(bar.angle + 128),
            ) {
                if shadows {
                    out.push(shadow_of(
                        inst,
                        self.entity_shadow_offset(pos, 4.0),
                        pos[2] - 0.5,
                    ));
                }
                out.push(inst);
            }
        }
        for bench in &world.benches.b {
            let pos = ground(bench.x, bench.y, bench.layer, 0);
            if let Some(inst) = object_sprite(
                style,
                &self.atlas,
                usize::from(ppc_sim::benches::OBJ_BENCH),
                bench.frame(),
                pos,
                // The art faces south, as `draw_angle` has it for the
                // static props: without the half turn it has its back to
                // the wrong side (checked against `GTA8.EXE`).
                sim_angle(bench.angle + 128),
            ) {
                if shadows {
                    out.push(shadow_of(
                        inst,
                        self.entity_shadow_offset(pos, 4.0),
                        pos[2] - 0.5,
                    ));
                }
                out.push(inst);
            }
        }
        for c in &world.crates.c {
            let pos = ground(c.x, c.y, c.layer, 0);
            let (obj, frame) = match c.smash_frame() {
                Some(f) => (ppc_sim::boxes::OBJ_CRATE_SMASH, f),
                None if c.intact() => (usize::from(ppc_sim::boxes::OBJ_CRATE_STACK), 0),
                None => continue,
            };
            if let Some(inst) = object_sprite(
                style,
                &self.atlas,
                obj,
                frame,
                pos,
                sim_angle(c.angle + 128),
            ) {
                if shadows && c.intact() {
                    out.push(shadow_of(
                        inst,
                        self.entity_shadow_offset(pos, 4.0),
                        pos[2] - 0.5,
                    ));
                }
                out.push(inst);
            }
        }
        for barrel in &world.barrels.b {
            let pos = ground(barrel.x, barrel.y, barrel.layer, 0);
            if let Some(inst) = object_sprite(
                style,
                &self.atlas,
                usize::from(ppc_sim::barrels::OBJ_BARREL),
                barrel.frame(),
                pos,
                sim_angle(barrel.angle + 128),
            ) {
                if shadows {
                    out.push(shadow_of(
                        inst,
                        self.entity_shadow_offset(pos, 4.0),
                        pos[2] - 0.5,
                    ));
                }
                out.push(inst);
            }
        }
        // Draw trash can bodies before lids so upright lids sit cleanly on top.
        for pass_lids in [false, true] {
            for bin in &world.bins.b {
                if bin.is_lid() != pass_lids {
                    continue;
                }
                let mut pos = ground(bin.x, bin.y, bin.layer, 0);
                if pass_lids && !bin.knocked {
                    pos[2] += 0.01;
                }
                let kind = usize::from(bin.kind);
                let frame = if style.objects.get(kind).is_some_and(|o| o.status == 0) {
                    bin.frame()
                } else {
                    0
                };
                if let Some(inst) = object_sprite(
                    style,
                    &self.atlas,
                    kind,
                    frame,
                    pos,
                    sim_angle(bin.angle + 128),
                ) {
                    if shadows && !pass_lids && !bin.knocked {
                        out.push(shadow_of(
                            inst,
                            self.entity_shadow_offset(pos, 4.0),
                            pos[2] - 0.5,
                        ));
                    }
                    out.push(inst);
                }
            }
        }
        for hyd in &world.hydrants.h {
            let pos = ground(hyd.x, hyd.y, hyd.layer, 0);
            if let Some(inst) = object_sprite(
                style,
                &self.atlas,
                usize::from(ppc_sim::hydrants::OBJ_HYDRANT),
                hyd.frame(),
                pos,
                sim_angle(hyd.angle + 128),
            ) {
                if shadows && !hyd.smashed {
                    out.push(shadow_of(
                        inst,
                        self.entity_shadow_offset(pos, 4.5),
                        pos[2] - 0.5,
                    ));
                }
                out.push(inst);
            }
            if hyd.spraying() {
                let phase = hyd.spray_phase();
                let splash_pos = ground(hyd.origin_x, hyd.origin_y, hyd.layer, 1);
                out.extend(object_sprite(
                    style,
                    &self.atlas,
                    ppc_sim::marks::OBJ_SPLASH,
                    (phase / 2) % 12,
                    splash_pos,
                    sim_angle((phase as i32 * 13) & 255),
                ));
                for (k, &lift) in [7, 15, 23].iter().enumerate() {
                    let jet_pos = ground(hyd.origin_x, hyd.origin_y, hyd.layer, lift);
                    let jet_obj = if k == 2 {
                        ppc_sim::service::OBJ_WATER_JET_END
                    } else {
                        ppc_sim::service::OBJ_WATER_JET
                    };
                    out.extend(object_sprite(
                        style,
                        &self.atlas,
                        jet_obj,
                        0,
                        jet_pos,
                        sim_angle((phase as i32 * 29 + k as i32 * 85) & 255),
                    ));
                }
                let cap_pos = ground(hyd.origin_x, hyd.origin_y, hyd.layer, 28);
                out.extend(object_sprite(
                    style,
                    &self.atlas,
                    ppc_sim::marks::OBJ_SPLASH,
                    (phase / 2 + 5) % 12,
                    cap_pos,
                    sim_angle((phase as i32 * 19 + 64) & 255),
                ));
            }
        }
        for p in game.peds() {
            let pos = p.pose.pos.to_array();
            if let Some(inst) =
                ped_sprite(style, &self.atlas, p.frame, p.table, pos, p.pose.draw_angle)
            {
                if shadows {
                    cast(&mut out, Caster::Ped(p.slot), inst, pos, 4.0);
                }
                out.push(inst);
            }
            if let Some(f) = p.burning {
                out.extend(flames(style, &self.atlas, f, pos));
            }
        }
        let player_under = world.player_under_car();
        if player_under && let Some((pose, f)) = frame.player {
            let pos = pose.pos.to_array();
            if let Some(inst) = self.ped_sprite(f, pos, pose.draw_angle) {
                if shadows {
                    cast(&mut out, Caster::Player, inst, pos, 4.0);
                }
                out.push(inst);
            }
        }
        for crane in world.mission.iter().flat_map(|vm| &vm.cranes) {
            let pos = from_sim(crane.position());
            if let Some(car) = crane.cargo() {
                push_car(
                    &mut out,
                    style,
                    &self.atlas,
                    car.model_index,
                    (car.remap + 1) as u8,
                    pos,
                    sim_angle(car.angle),
                    0,
                );
            }
            out.extend(object_sprite(
                style,
                &self.atlas,
                0x1e,
                0,
                pos,
                sim_angle(crane.angle),
            ));
        }
        for c in world.standing_cars() {
            let angle = sim_angle(c.face + 128);
            let pos = from_sim(c.pos);
            let start = out.len();
            push_car(
                &mut out,
                style,
                &self.atlas,
                c.model,
                c.remap,
                pos,
                angle,
                c.deltas,
            );
            if shadows && let Some(&body) = out.get(start) {
                cast(&mut out, Caster::Parked(c.pos), body, pos, 7.0);
            }
        }
        for t in game.traffic() {
            let pos = t.pose.pos.to_array();
            if t.wrecked
                && let Some(ci) = style.cars.get(t.model)
                && let Some(ws) = ppc_render::sprites::wreck_sprite(style, ci.vtype)
            {
                if let Some(inst) = own_sprite(style, &self.atlas, ws, pos, t.pose.draw_angle) {
                    if shadows {
                        cast(&mut out, Caster::Traffic(t.serial), inst, pos, 7.0);
                    }
                    out.push(inst);
                }
            } else {
                let start = out.len();
                push_car(
                    &mut out,
                    style,
                    &self.atlas,
                    t.model,
                    t.remap,
                    pos,
                    t.pose.draw_angle,
                    t.deltas,
                );
                if shadows && let Some(&body) = out.get(start) {
                    cast(&mut out, Caster::Traffic(t.serial), body, pos, 7.0);
                }
                if world.is_tank(t.model) {
                    let heading = t.pose.draw_angle - std::f32::consts::PI;
                    out.extend(turret(style, &self.atlas, pos, heading));
                }
            }
            if t.cop == 4 {
                use ppc_sim::ppc_fixed::trig::{cos, sin};
                let ba = (t.face + 64) & 255;
                let bx = t.x + i64::from(sin(ba)) * 32 * 4;
                let by = t.y - i64::from(cos(ba)) * 32 * 4;
                let bpos = ground(bx, by, t.layer, 0);
                out.extend(object_sprite(
                    style,
                    &self.atlas,
                    OBJ_BARRIER,
                    0,
                    bpos,
                    sim_angle(t.face + 128),
                ));
            }
            if t.fuse > 0 {
                out.extend(fire_sprite(
                    style,
                    &self.atlas,
                    t.fuse,
                    t.pose.pos.to_array(),
                ));
            }
        }
        if let (Some((pose, model, remap)), Some((deltas, fuse))) = (frame.car, world.driven_look())
        {
            let pos = pose.pos.to_array();
            let start = out.len();
            push_car(
                &mut out,
                style,
                &self.atlas,
                model,
                remap,
                pos,
                pose.draw_angle,
                deltas,
            );
            if shadows && let Some(&body) = out.get(start) {
                cast(&mut out, Caster::Driven, body, pos, 7.0);
            }
            if world.is_tank(model)
                && let Some(d) = &world.driven
            {
                let heading = pose.draw_angle - std::f32::consts::PI + sim_angle(d.turret);
                out.extend(turret(style, &self.atlas, pos, heading));
            }
            if fuse > 0 {
                out.extend(fire_sprite(style, &self.atlas, fuse, pos));
            }
        }
        for c in world.carriages() {
            let (x, y) = (c.body.0 as i32, c.body.1 as i32);
            let z = world.map.ground_z(x, y, c.layer);
            let xy = |p: (i64, i64)| {
                let r = from_sim([p.0 as i32, p.1 as i32, 0]);
                [r[0], r[1]]
            };
            let body = xy(c.body);
            let front = xy(c.front);
            let back = xy(c.back);
            let angle = sim_angle(c.angle + 128);
            if c.layer >= 4 {
                let street_z = world.map.ground_z(x, y, 3);
                ppc_render::sprites::push_carriage_shadow(
                    &mut out,
                    style,
                    &self.atlas,
                    body,
                    front,
                    back,
                    from_sim([0, 0, street_z])[2],
                    angle,
                    c.first,
                    c.last,
                );
            }
            ppc_render::sprites::push_carriage(
                &mut out,
                style,
                &self.atlas,
                body,
                front,
                back,
                from_sim([0, 0, z])[2],
                angle,
                c.first,
                c.last,
            );
        }
        if !player_under && let Some((pose, f)) = frame.player {
            let pos = pose.pos.to_array();
            if let Some(inst) = self.ped_sprite(f, pos, pose.draw_angle) {
                if shadows {
                    cast(&mut out, Caster::Player, inst, pos, 4.0);
                }
                out.push(inst);
            }
        }
        // In the air, over everything: the shots, the fires and the
        // explosions. The art of a shot faces south; the rocket's and the
        // flame's point back along the flight.
        let w = &world.weapons;
        for sh in w.shots.iter().filter(|s| s.alive) {
            let pos = ground(sh.x, sh.y, sh.layer, 4);
            let (object, frame, angle) = match sh.kind {
                Kind::Bullet => (OBJ_BULLET, 0, sh.heading + 128),
                // The tank's shell is drawn as the rocket (owner, DOSBox-X).
                Kind::Rocket | Kind::Shell => (OBJ_ROCKET, sh.frame - 1, sh.heading),
                Kind::Flame => (OBJ_FLAME, sh.frame - 1, sh.heading),
            };
            let frame = usize::try_from(frame).unwrap_or(0);
            out.extend(
                object_sprite(style, &self.atlas, object, frame, pos, sim_angle(angle)).map(unlit),
            );
        }
        for f in w.fires.iter().filter(|f| f.ticks > 0) {
            let pos = ground(f.x, f.y, f.layer, 0);
            out.extend(flames(style, &self.atlas, f.frame as usize, pos));
        }
        // An explosion is four quarter sprites a block across, each with
        // its own run of frames, a pixel short of a block apart down the
        // screen so the halves meet.
        for b in w.blasts.iter().filter(|b| b.frame > 0) {
            for q in 0..4usize {
                let dx = if q & 1 != 0 { 16 } else { -16 };
                let dy = if q & 2 != 0 { 15 } else { -15 };
                let n = q * weapons::BLAST_FRAMES as usize + (b.frame - 1) as usize;
                let Some(sprite) = style.sprite_index(SpriteCategory::Ex, n) else {
                    continue;
                };
                let pos = ground(b.x + (dx << 16), b.y + (dy << 16), b.layer, 8);
                out.extend(own_sprite(style, &self.atlas, sprite, pos, 0.0).map(unlit));
            }
        }
        for j in world.service.water_jets(&world.traffic) {
            let obj = if j.end {
                ppc_sim::service::OBJ_WATER_JET_END
            } else {
                ppc_sim::service::OBJ_WATER_JET
            };
            let pos = ground(j.x, j.y, j.layer, 2);
            out.extend(object_sprite(
                style,
                &self.atlas,
                obj,
                0,
                pos,
                sim_angle(j.angle + 128),
            ));
        }
        for c in world.marks.air_sprites() {
            let pos = ground(c.x, c.y, c.layer, 10);
            out.extend(object_sprite(
                style,
                &self.atlas,
                c.object,
                c.frame,
                pos,
                0.0,
            ));
        }
        for particle in game.impact_sprites() {
            let z = world.map.ground_z(particle.x, particle.y, particle.layer);
            let pos = from_sim([particle.x, particle.y, z.saturating_add(particle.height)]);
            let sprites = object_sprite(
                style,
                &self.atlas,
                particle.object,
                particle.frame,
                pos,
                sim_angle(particle.angle + 128),
            );
            if particle.spark {
                out.extend(sprites.map(unlit));
            } else {
                out.extend(sprites);
            }
        }
        self.shadow_history = history;
        out
    }

    /// Build the city again where the mission has edited the map since it
    /// was last built (`CHANGE_BLOCK`, `CHANGE_TYPE`, a door's field): the
    /// chunks edited, or the whole city when the spare room is used up.
    /// Says whether it did, so the pause map can be drawn again too.
    pub fn sync_map(&mut self, gpu: &Gpu, world: &ppc_sim::world::World) -> bool {
        let revision = world.map.revision();
        if revision == self.map_revision {
            return false;
        }
        let cmp = world.map.cmp();
        let patched = revision > self.map_revision && {
            let cells = world.map.edited_since(self.map_revision).iter();
            let cells = cells
                .filter_map(|&(x, y)| Some((usize::try_from(x).ok()?, usize::try_from(y).ok()?)));
            self.mesh
                .rebuild_blocks(cmp, self.banks, &self.door_faces, cells);
            self.city.patch_mesh(&gpu.queue, &self.mesh)
        };
        if !patched {
            self.mesh = CityMesh::build_with_doors(cmp, self.banks, &self.door_faces);
            self.city.set_mesh(&gpu.device, &gpu.queue, &self.mesh);
        }
        let heightmap = build_heightmap(cmp);
        self.lights.update_heightmap(&gpu.queue, &heightmap);
        self.city.update_heightmap(&gpu.queue, &heightmap);
        self.map_revision = revision;
        true
    }

    /// Show each mission door's frame now (`ppc_sim::mission::Door`).
    pub fn sync_doors(&mut self, gpu: &Gpu, world: &ppc_sim::world::World) {
        if let Some(vm) = &world.mission {
            let frames = vm.doors.iter().enumerate();
            self.city.set_doors(
                &gpu.queue,
                frames.map(|(k, d)| (k, usize::from(d.first) + usize::from(d.frame))),
            );
        }
    }

    fn entity_shadow_offset(&self, pos: [f32; 3], height: f32) -> [f32; 2] {
        let sun_off = self.last_atmo.ground_shadow_offset(height);
        let night = ((self.last_atmo.night_factor - 0.30) / 0.50).clamp(0.0, 1.0);
        if night <= 0.01 || !self.atmosphere.lights_active() {
            return sun_off;
        }
        crate::shadows::blend(
            pos,
            height,
            sun_off,
            night,
            &self.nearby_streetlights,
            &self.active_headlights,
        )
    }

    /// Collect dynamic lights (car headlights/taillights, siren strobes,
    /// streetlights, traffic light halos, fires, explosions, and shots) for
    /// this frame.
    pub fn sync_lights(&mut self, game: &crate::game::Game, camera: &Camera, seconds: f64) {
        self.shadow_history.begin(seconds);
        self.light_splats.clear();
        self.shader_lights.clear();
        self.light_occluders.clear();
        self.nearby_streetlights.clear();
        self.active_headlights.clear();
        self.splash_cars.clear();
        self.grass_cars.clear();
        if !self.atmosphere.is_enhanced() {
            return;
        }
        self.last_atmo = AtmosphereFrame::evaluate(&self.atmosphere, seconds);
        let atmo = &self.last_atmo;
        let cam_xy = [camera.eye.x, camera.eye.y];
        let max_dist_sq = 980.0_f32 * 980.0;
        let in_range = |x: f32, y: f32| {
            let dx = x - cam_xy[0];
            let dy = y - cam_xy[1];
            dx * dx + dy * dy <= max_dist_sq
        };
        let world = &game.world;
        let frame = game.frame();

        // Collect nearby moving cars on grassy fields for kicked-up leaves.
        {
            let on_grass = |pos: [f32; 3]| -> bool {
                let bx = (pos[0] / 64.0).floor() as i32;
                let by = (pos[1] / 64.0).floor() as i32;
                let layer = ((pos[2] / 64.0).round() as i32).clamp(0, 7);
                world.map.ground_type(bx, by, layer) == ppc_sim::map::ground::FIELD
            };
            let mut add = |pos: [f32; 3], vel_xy: [f32; 2], draw_angle: f32| {
                if in_range(pos[0], pos[1]) && on_grass(pos) {
                    let heading = draw_angle - std::f32::consts::PI;
                    self.grass_cars.push(GrassCar {
                        pos,
                        vel_xy,
                        fwd: [heading.sin(), -heading.cos()],
                        right: [heading.cos(), heading.sin()],
                    });
                }
            };
            if let Some((pose, _, _)) = frame.car {
                add(
                    pose.pos.to_array(),
                    game.player_car_vel_xy(),
                    pose.draw_angle,
                );
            }
            for t in game.traffic() {
                if !t.wrecked {
                    add(t.pose.pos.to_array(), t.vel_xy, t.pose.draw_angle);
                }
            }
        }

        // Collect nearby moving cars on paved streets for dynamic puddle splashes.
        if atmo.wetness > 0.14 {
            let is_paved = |pos: [f32; 3]| -> bool {
                let bx = (pos[0] / 64.0).floor() as i32;
                let by = (pos[1] / 64.0).floor() as i32;
                let layer = ((pos[2] / 64.0).round() as i32).clamp(0, 7);
                matches!(
                    world.map.ground_type(bx, by, layer),
                    ppc_sim::map::ground::ROAD | ppc_sim::map::ground::PAVEMENT
                )
            };
            if let Some((pose, _, _)) = frame.car {
                let pos = pose.pos.to_array();
                let vel_xy = game.player_car_vel_xy();
                if in_range(pos[0], pos[1]) && is_paved(pos) {
                    let heading = pose.draw_angle - std::f32::consts::PI;
                    self.splash_cars.push(SplashCar {
                        pos,
                        vel_xy,
                        fwd: [heading.sin(), -heading.cos()],
                        right: [heading.cos(), heading.sin()],
                    });
                }
            }
            for t in game.traffic() {
                if !t.wrecked {
                    let pos = t.pose.pos.to_array();
                    if in_range(pos[0], pos[1]) && is_paved(pos) {
                        let heading = t.pose.draw_angle - std::f32::consts::PI;
                        self.splash_cars.push(SplashCar {
                            pos,
                            vel_xy: t.vel_xy,
                            fwd: [heading.sin(), -heading.cos()],
                            right: [heading.cos(), heading.sin()],
                        });
                    }
                }
            }
        }

        if !self.atmosphere.lights_active() {
            return;
        }
        let lamp_gain = (atmo.night_factor + atmo.rain_intensity * 0.35).clamp(0.0, 1.0);

        // Priority-scored candidate shader lights: (priority_score, ShaderLight).
        let mut candidates: Vec<(f32, ShaderLight)> = Vec::with_capacity(64);
        let mut add_shader = |light: ShaderLight, boost: f32| {
            let dx = light.pos[0] - cam_xy[0];
            let dy = light.pos[1] - cam_xy[1];
            let dist = (dx * dx + dy * dy).sqrt();
            // Lower score = higher priority.
            candidates.push((dist - boost, light));
        };

        // Helper for a vehicle's twin headlights and siren strobes.
        let mut emit_car = |pos: [f32; 3],
                            layer: i32,
                            draw_angle: f32,
                            deltas: u32,
                            headlights: bool,
                            priority: f32| {
            if !in_range(pos[0], pos[1]) {
                return;
            }
            let heading = draw_angle - std::f32::consts::PI;
            let fwd = [heading.sin(), -heading.cos()];

            if headlights && lamp_gain > 0.12 {
                // Keep the original emitter position tucked just behind the painted
                // front bumper; the car's opaque sprite silhouette masks the beam
                // via the hardware stencil buffer (and self-light exclusion in
                // sprites.wgsl) so twin beams emerge directly from the headlamps.
                let origin_xy = [pos[0] + fwd[0] * 14.0, pos[1] + fwd[1] * 14.0];
                self.active_headlights.push((origin_xy, fwd));

                // Procedural twin-beam automotive headlight gobo projection.
                // Tilted along a ramp, or the road climbing ahead hides it.
                const BEAM_REACH: f32 = 148.0;
                let gobo_intensity = (0.34 + atmo.fog_density * 0.22) * lamp_gain;
                let climb = beam_climb(&world.map, origin_xy, fwd, BEAM_REACH, pos[2], layer);
                self.light_splats.push(
                    LightInstance::cone(
                        [origin_xy[0], origin_xy[1], pos[2] + 3.0],
                        BEAM_REACH,
                        [1.0, 0.95, 0.80],
                        gobo_intensity,
                        fwd,
                        0.72,
                        0.16,
                    )
                    .climbing(climb),
                );

                // True spotlight illuminating the asphalt, lane markings, peds & walls.
                add_shader(
                    ShaderLight::spot(
                        [origin_xy[0], origin_xy[1], pos[2] + 16.0],
                        195.0,
                        [1.0, 0.94, 0.78],
                        2.10 * lamp_gain,
                        fwd,
                        0.72,
                        0.16,
                    ),
                    priority,
                );
            }

            // Emergency siren strobes (deltas 15 & 16 alternate red/blue).
            const SIREN_A: u32 = 1 << 15;
            const SIREN_B: u32 = 1 << 16;
            if (deltas & (SIREN_A | SIREN_B)) != 0 {
                let red = (deltas & SIREN_A) != 0;
                let col = if red {
                    [1.0, 0.08, 0.06]
                } else {
                    [0.10, 0.36, 1.0]
                };
                let strobe_pos = [pos[0], pos[1], pos[2] + 14.0];
                self.light_splats
                    .push(LightInstance::point(strobe_pos, 96.0, col, 0.52));
                add_shader(
                    ShaderLight::point([pos[0], pos[1], pos[2] + 24.0], 175.0, col, 1.55),
                    420.0,
                );
            }
        };

        if let (Some((pose, _, _)), Some((deltas, _)), Some(d)) =
            (frame.car, world.driven_look(), world.driven.as_ref())
        {
            emit_car(
                pose.pos.to_array(),
                d.layer,
                pose.draw_angle,
                deltas,
                true,
                500.0,
            );
        }
        for t in game.traffic() {
            if !t.wrecked {
                emit_car(
                    t.pose.pos.to_array(),
                    t.layer,
                    t.pose.draw_angle,
                    t.deltas,
                    t.has_driver,
                    220.0,
                );
            }
        }
        drop(emit_car);
        for t in game.traffic() {
            if t.fuse > 0 {
                let pos = t.pose.pos.to_array();
                if in_range(pos[0], pos[1]) {
                    let flicker = 0.85 + 0.15 * ((seconds * 17.0 + pos[0] as f64).sin() as f32);
                    let col = [1.0, 0.44, 0.10];
                    self.light_splats.push(LightInstance::point(
                        [pos[0], pos[1], pos[2] + 8.0],
                        92.0,
                        col,
                        0.62 * flicker,
                    ));
                    add_shader(
                        ShaderLight::point(
                            [pos[0], pos[1], pos[2] + 22.0],
                            155.0,
                            col,
                            1.25 * flicker,
                        ),
                        360.0,
                    );
                }
            }
        }

        // Streetlights (warm overhead lamp bulbs + sodium-vapour pools along curbs).
        if lamp_gain > 0.16 {
            let pool_col = [1.0, 0.70, 0.30];
            let bulb_col = [1.0, 0.92, 0.72];
            for &pos in &self.streetlights {
                if !in_range(pos[0], pos[1]) {
                    continue;
                }
                self.nearby_streetlights.push([pos[0], pos[1]]);
                // Warm sodium pool spilling over sidewalk and road lane.
                self.light_splats.push(LightInstance::point(
                    [pos[0], pos[1], pos[2] + 3.0],
                    118.0,
                    pool_col,
                    0.22 * lamp_gain,
                ));
                // Subtle glowing overhead lamp fixture hot spot.
                self.light_splats.push(LightInstance::point(
                    [pos[0], pos[1], pos[2] + 26.0],
                    14.0,
                    bulb_col,
                    0.36 * lamp_gain,
                ));
                add_shader(
                    ShaderLight::point(
                        [pos[0], pos[1], pos[2] + 48.0],
                        150.0,
                        pool_col,
                        0.52 * lamp_gain,
                    ),
                    90.0,
                );
            }
        }

        // Traffic light glows.
        let lamp_glow_radius = if game.has_overhead_lamps() {
            54.0
        } else {
            42.0
        };
        for lamp in game.lamps() {
            let pos = lamp.pos;
            if !in_range(pos[0], pos[1]) {
                continue;
            }
            let col = match lamp.light {
                ppc_sim::traffic::roads::Light::Red => [1.0, 0.12, 0.08],
                ppc_sim::traffic::roads::Light::Amber => [1.0, 0.68, 0.08],
                ppc_sim::traffic::roads::Light::Green => [0.12, 1.0, 0.30],
            };
            self.light_splats.push(LightInstance::point(
                [pos[0], pos[1], pos[2] + 4.0],
                lamp_glow_radius,
                col,
                0.20 + 0.38 * lamp_gain,
            ));
        }

        // Weapon fires, explosions, and muzzle/tracer flashes.
        let ground = |x: i64, y: i64, layer: i32, lift: i32| {
            let z = world.map.ground_z(x as i32, y as i32, layer);
            ppc_render::sprites::from_sim([x as i32, y as i32, z + (lift << 16)])
        };
        let w = &world.weapons;
        for f in w.fires.iter().filter(|f| f.ticks > 0) {
            let pos = ground(f.x, f.y, f.layer, 2);
            if in_range(pos[0], pos[1]) {
                let flicker = 0.84 + 0.16 * ((seconds * 21.0 + pos[1] as f64).sin() as f32);
                let col = [1.0, 0.42, 0.08];
                self.light_splats
                    .push(LightInstance::point(pos, 86.0, col, 0.58 * flicker));
                add_shader(
                    ShaderLight::point([pos[0], pos[1], pos[2] + 18.0], 145.0, col, 1.20 * flicker),
                    340.0,
                );
            }
        }
        for b in w.blasts.iter().filter(|b| b.frame > 0) {
            let pos = ground(b.x, b.y, b.layer, 8);
            if in_range(pos[0], pos[1]) {
                let col = [1.0, 0.68, 0.24];
                self.light_splats
                    .push(LightInstance::point(pos, 220.0, col, 1.10));
                add_shader(
                    ShaderLight::point([pos[0], pos[1], pos[2] + 28.0], 280.0, col, 2.2),
                    700.0,
                );
            }
        }
        for sh in w.shots.iter().filter(|s| s.alive) {
            let pos = ground(sh.x, sh.y, sh.layer, 4);
            if in_range(pos[0], pos[1]) {
                let (radius, col, intensity) = match sh.kind {
                    ppc_sim::weapons::Kind::Bullet => (12.0, [1.0, 0.82, 0.40], 0.08),
                    ppc_sim::weapons::Kind::Rocket | ppc_sim::weapons::Kind::Shell => {
                        (32.0, [1.0, 0.66, 0.22], 0.34)
                    }
                    ppc_sim::weapons::Kind::Flame => (44.0, [1.0, 0.48, 0.12], 0.42),
                };
                self.light_splats
                    .push(LightInstance::point(pos, radius, col, intensity));
            }
        }

        candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.shader_lights.extend(
            candidates
                .into_iter()
                .take(MAX_SHADER_LIGHTS)
                .map(|(_, l)| l),
        );

        // Gather nearby peds, vehicles & street props (crates, cones, barricades,
        // payphones, bins, barrels, etc.) so car headlights cast real perspective
        // shadows behind them across the asphalt.
        if self.atmosphere.shadows_active() && lamp_gain > 0.12 {
            let mut occs: Vec<(f32, LightOccluder)> = Vec::with_capacity(96);
            let mut push_occ = |pos: [f32; 3], radius: f32| {
                let dx = pos[0] - cam_xy[0];
                let dy = pos[1] - cam_xy[1];
                let d2 = dx * dx + dy * dy;
                if d2 <= max_dist_sq {
                    occs.push((d2, LightOccluder { pos, radius }));
                }
            };
            if let Some((pose, _)) = frame.player {
                push_occ(pose.pos.to_array(), 7.5);
            }
            if let Some((pose, _, _)) = frame.car {
                push_occ(pose.pos.to_array(), 15.5);
            }
            for p in game.peds() {
                push_occ(p.pose.pos.to_array(), 7.5);
            }
            for t in game.traffic() {
                push_occ(t.pose.pos.to_array(), 15.5);
            }
            for c in world.standing_cars() {
                push_occ(ppc_render::sprites::from_sim(c.pos), 15.5);
            }
            for p in &world.pickups.p {
                if matches!(p.state, ppc_sim::pickups::PickupState::Crate) {
                    push_occ(ground(p.x, p.y, p.layer, 0), 8.5);
                }
            }
            for cone in &world.cones.c {
                if !cone.knocked {
                    push_occ(ground(cone.x, cone.y, cone.layer, 0), 5.0);
                }
            }
            for bar in &world.barricades.b {
                push_occ(ground(bar.x, bar.y, bar.layer, 0), 10.0);
            }
            for bench in &world.benches.b {
                push_occ(ground(bench.x, bench.y, bench.layer, 0), 6.5);
            }
            for barrel in &world.barrels.b {
                push_occ(ground(barrel.x, barrel.y, barrel.layer, 0), 7.5);
            }
            for c in &world.crates.c {
                if c.intact() {
                    push_occ(ground(c.x, c.y, c.layer, 0), 8.5);
                }
            }
            for bin in &world.bins.b {
                if !bin.is_lid() && !bin.knocked {
                    push_occ(ground(bin.x, bin.y, bin.layer, 0), 7.0);
                }
            }
            for hyd in &world.hydrants.h {
                if !hyd.smashed {
                    push_occ(ground(hyd.x, hyd.y, hyd.layer, 0), 6.0);
                }
            }
            if let Some(vm) = &world.mission {
                for p in &vm.phones {
                    let [bx, by, bz] = p.block;
                    let (x, y) = (
                        ppc_sim::ppc_fixed::fx::block_centre(bx),
                        ppc_sim::ppc_fixed::fx::block_centre(by),
                    );
                    let layer = world.map.stand_layer(bx, by).unwrap_or(bz);
                    push_occ(ground(i64::from(x), i64::from(y), layer, 0), 7.0);
                }
            }
            for &o in &self.static_occluders {
                push_occ(o.pos, o.radius);
            }
            occs.sort_by(|a, b| a.0.total_cmp(&b.0));
            self.light_occluders
                .extend(occs.into_iter().take(MAX_OCCLUDERS).map(|(_, o)| o));
        }
    }

    /// Draw the city, its objects and `extra` sprites.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        size: (u32, u32),
        camera: &Camera,
        seconds: f64,
        extra: &[SpriteInstance],
    ) {
        self.depth.fit(&gpu.device, size);
        self.city.animate(&gpu.queue, seconds);
        // Past 21:9 the scene is drawn in a band, black either side.
        let [x, y, w, h] = ppc_render::camera::pillarbox(size.0, size.1);
        let aspect = w as f32 / h.max(1) as f32;
        self.city.prepare(&gpu.queue, camera, aspect);
        self.last_atmo = self.city.prepare_atmosphere(
            &gpu.queue,
            camera,
            aspect,
            &self.atmosphere,
            seconds,
            &self.shader_lights,
            &self.light_occluders,
        );
        self.city.render_shadow_pass(encoder);
        self.batch.clear();
        self.batch.extend(&self.statics);
        if self.atmosphere.shadows_active() {
            let tree_off = self.last_atmo.ground_shadow_offset(10.0);
            for &(inst, ground_z) in &self.canopy_statics {
                self.batch.push(shadow_of(inst, tree_off, ground_z));
            }
        }
        for &s in extra {
            self.batch.push(s);
        }
        self.sprites
            .prepare(&gpu.device, &gpu.queue, camera, aspect, &mut self.batch);
        let active_splats = if self.atmosphere.lights_active() {
            &self.light_splats[..]
        } else {
            &[]
        };
        self.lights
            .prepare(&gpu.device, &gpu.queue, camera, aspect, active_splats);
        let rain_intensity = if self.atmosphere.is_enhanced() {
            self.last_atmo.rain_intensity
        } else {
            0.0
        };
        let rain_tint = ppc_render::glam::Vec3::new(0.76, 0.84, 0.96)
            * (0.55 + 0.45 * (1.0 - self.last_atmo.night_factor) + self.last_atmo.lightning * 0.6);
        let splash_wetness = if self.atmosphere.is_enhanced() {
            self.last_atmo.wetness
        } else {
            0.0
        };
        let splash_tint = ppc_render::glam::Vec3::new(0.84, 0.90, 0.98)
            * (0.42 + 0.58 * (1.0 - self.last_atmo.night_factor) + self.last_atmo.lightning * 0.65);
        self.weather_fx.prepare_splashes(
            &gpu.queue,
            camera,
            aspect,
            seconds,
            splash_wetness,
            splash_tint,
            &self.splash_cars,
        );
        let foliage_light = ppc_render::glam::Vec3::new(
            1.0 - 0.25 * self.last_atmo.night_factor,
            1.0 - 0.15 * self.last_atmo.night_factor,
            1.0,
        ) * (0.38
            + 0.62 * (1.0 - self.last_atmo.night_factor)
            + self.last_atmo.lightning * 0.5);
        self.foliage_fx.prepare(
            &gpu.queue,
            camera,
            aspect,
            seconds,
            splash_wetness,
            foliage_light,
            &self.grass_cars,
        );
        self.weather_fx.prepare(
            &gpu.queue,
            camera,
            aspect,
            seconds,
            rain_intensity,
            self.last_atmo.wind,
            rain_tint,
        );
        let clear = if self.atmosphere.is_enhanced() {
            let f = self.last_atmo.fog_color;
            let to_srgb = |c: f32| f64::from(c.clamp(0.0, 1.0).powf(1.0 / 2.2));
            wgpu::Color {
                r: to_srgb(f.x),
                g: to_srgb(f.y),
                b: to_srgb(f.z),
                a: 1.0,
            }
        } else {
            SKY
        };
        let use_bloom = self.atmosphere.post_active();
        let ssr_active = self.atmosphere.reflections_active()
            && self.last_atmo.wetness > 0.14
            && self.city.debug_view == DebugView::Normal;
        self.ssr_drawn = ssr_active;
        if use_bloom || ssr_active {
            self.post.fit(&gpu.device, size);
        }
        if ssr_active {
            {
                let mut pass = ppc_render::city::begin_scene_ssr(
                    encoder,
                    self.post.scene_view(),
                    self.post.gbuf_view(),
                    &self.depth,
                    clear,
                );
                pass.set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
                pass.set_scissor_rect(x, y, w, h);
                self.city.draw_ssr(&mut pass);
                self.sprites
                    .draw_ssr(&mut pass, self.city.atmosphere_bind_group());
                self.lights.draw_ssr(&mut pass);
            }
            let ssr_target = if use_bloom {
                self.post.ssr_view()
            } else {
                view
            };
            self.post.render_ssr(
                &gpu.queue,
                encoder,
                ssr_target,
                SsrParams {
                    camera,
                    aspect,
                    viewport: [x, y, w, h],
                    atmo: &self.last_atmo,
                    seconds,
                },
            );
            {
                let mut pass =
                    ppc_render::city::begin_weather_pass(encoder, ssr_target, &self.depth);
                pass.set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
                pass.set_scissor_rect(x, y, w, h);
                self.foliage_fx.draw(&mut pass);
                self.weather_fx.draw(&mut pass);
            }
            if use_bloom {
                self.post.render(
                    &gpu.queue,
                    encoder,
                    view,
                    &self.last_atmo,
                    PostParams {
                        bloom: self.atmosphere.bloom,
                        ssr_source: true,
                    },
                );
            }
        } else {
            let scene_target = if use_bloom {
                self.post.scene_view()
            } else {
                view
            };
            {
                let mut pass =
                    ppc_render::city::begin_scene(encoder, scene_target, &self.depth, clear);
                pass.set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
                pass.set_scissor_rect(x, y, w, h);
                self.city.draw(&mut pass);
                self.sprites
                    .draw(&mut pass, self.city.atmosphere_bind_group());
                self.lights.draw(&mut pass);
                self.foliage_fx.draw(&mut pass);
                self.weather_fx.draw(&mut pass);
            }
            if use_bloom {
                self.post.render(
                    &gpu.queue,
                    encoder,
                    view,
                    &self.last_atmo,
                    PostParams {
                        bloom: self.atmosphere.bloom,
                        ssr_source: false,
                    },
                );
            }
        }
    }

    /// Draw the 2D original HUD inside the pillarboxed game viewport.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_hud(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        size: (u32, u32),
        hud: &crate::hud::HudState,
        world: &ppc_sim::world::World,
        paused: bool,
    ) {
        let viewport = ppc_render::camera::pillarbox(size.0, size.1);
        let aspect = viewport[2] as f32 / viewport[3].max(1) as f32;
        let vw = HUD_VIRTUAL_H * aspect;
        let brief_bottom = HUD_VIRTUAL_H;
        #[cfg(target_arch = "wasm32")]
        let brief_bottom = brief_bottom * (1.0 - crate::web::brief_inset());
        #[cfg(not(target_arch = "wasm32"))]
        let touch_row = [0.0; 2];
        #[cfg(target_arch = "wasm32")]
        let touch_row = crate::web::hud_row().map(|f| HUD_VIRTUAL_H * f);
        let _row_top = hud.build(
            world,
            &self.hud_renderer,
            &mut self.hud_batch,
            vw,
            brief_bottom,
            touch_row,
            paused,
        );
        // Hidden, the row keeps its last place, so it is right when it returns.
        #[cfg(target_arch = "wasm32")]
        if touch_row[1] > 0.0 {
            crate::web::set_hud_row_top(_row_top / HUD_VIRTUAL_H);
        }
        self.hud_renderer.draw(
            &gpu.device,
            &gpu.queue,
            encoder,
            view,
            viewport,
            (vw, HUD_VIRTUAL_H),
            &self.hud_batch,
        );
    }

    /// The top block under a window pixel, described for the overlay.
    pub fn inspect(&self, camera: &Camera, size: (u32, u32), px: [f32; 2]) -> Option<String> {
        // In the band the scene is drawn in.
        let [x, y, w, h] = ppc_render::camera::pillarbox(size.0, size.1);
        let (w, h) = (w as f32, h.max(1) as f32);
        let (px, py) = (px[0] - x as f32, px[1] - y as f32);
        if !(0.0..w).contains(&px) || !(0.0..h).contains(&py) {
            return None;
        }
        let aspect = w / h;
        let ndc = [px / w * 2.0 - 1.0, 1.0 - py / h * 2.0];
        let map = &self.level.map;
        let block_px = f32::from(BLOCK_PX);
        // Walk down the layers: the first lid the ray meets is what shows.
        for z in (0..MAP_LAYERS).rev() {
            let hit = camera.ray_to_plane(aspect, ndc, (z + 1) as f32 * block_px)?;
            let (bx, by) = ((hit.x / block_px).floor(), (hit.y / block_px).floor());
            if bx < 0.0 || by < 0.0 || bx >= MAP_DIM as f32 || by >= MAP_DIM as f32 {
                continue;
            }
            let (bx, by) = (bx as usize, by as usize);
            let Some(b) = map.block(bx, by, z) else {
                continue;
            };
            if b.face(Face::Lid) == 0 && z > 0 {
                continue;
            }
            let district = map
                .districts
                .iter()
                .rev()
                .find(|d| {
                    !d.is_empty()
                        && (d.x as usize..d.x as usize + d.w as usize).contains(&bx)
                        && (d.y as usize..d.y as usize + d.h as usize).contains(&by)
                })
                .map_or("", |d| d.name.as_str());
            return Some(format!(
                "block {bx},{by},{z}  {district}\n{:?} slope {} lid {} rot {} remap {}\nW {} E {} N {} S {}{}{}",
                b.ground_type(),
                b.slope(),
                b.face(Face::Lid),
                b.lid_rotation(),
                b.remap(),
                b.face(Face::West),
                b.face(Face::East),
                b.face(Face::North),
                b.face(Face::South),
                if b.is_flat() { "  flat" } else { "" },
                if b.is_railway() { "  railway" } else { "" },
            ));
        }
        None
    }
}

/// The flames on a burning car: the fire object's seven frames, a frame
/// every three ticks of the fuse (AmiGTA1).
pub fn fire_sprite(
    style: &ppc_formats::style::Style,
    atlas: &SpriteAtlas,
    fuse: i32,
    pos: [f32; 3],
) -> Option<SpriteInstance> {
    flames(style, atlas, ((fuse / 3) % 7) as usize, pos)
}

/// A tank's turret on the hull centred at `pos`, its barrel pointing
/// `heading` radians clockwise from north (the barrel's art points north,
/// the dome's south):
/// the barrel, its centre [`ppc_sim::weapons::BARREL_PX`] ahead, then the dome over
/// its base, both a little above the hull so they win against its top.
fn turret(
    style: &ppc_formats::style::Style,
    atlas: &SpriteAtlas,
    pos: [f32; 3],
    heading: f32,
) -> impl Iterator<Item = SpriteInstance> {
    use ppc_render::sprites::SIM_SCALE;
    use ppc_sim::weapons;
    let ahead = weapons::BARREL_PX as f32 * SIM_SCALE;
    let barrel = [
        pos[0] + heading.sin() * ahead,
        pos[1] - heading.cos() * ahead,
        pos[2] + 1.0,
    ];
    let dome = [pos[0], pos[1], pos[2] + 2.0];
    let sprite =
        |object, at, angle| ppc_render::sprites::object_sprite(style, atlas, object, 0, at, angle);
    sprite(weapons::OBJ_BARREL, barrel, heading)
        .into_iter()
        .chain(sprite(
            weapons::OBJ_TURRET,
            dome,
            heading + std::f32::consts::PI,
        ))
}

/// How far a headlight beam from `origin` (map pixels) along `fwd` must
/// climb per pixel it reaches to stay on the road `reach` ahead, for a car
/// at height `car_z` on `layer`: up a ramp, or past its crest onto the
/// layer above; down one, or past its foot. Flat road gives 0. The beam
/// takes the shallowest climb that keeps it above every point it samples,
/// so the ground never hides it.
fn beam_climb(
    map: &ppc_sim::map::SimMap,
    origin: [f32; 2],
    fwd: [f32; 2],
    reach: f32,
    car_z: f32,
    layer: i32,
) -> f32 {
    use ppc_render::sprites::{SIM_SCALE, from_sim};
    use ppc_sim::map::ground;
    const SAMPLES: u8 = 8;
    let to_sim = |v: f32| (v / SIM_SCALE * 65536.0) as i32;
    let mut climb = None::<f32>;
    for i in 1..=SAMPLES {
        let t = reach * f32::from(i) / f32::from(SAMPLES);
        let (x, y) = (
            to_sim(origin[0] + fwd[0] * t),
            to_sim(origin[1] + fwd[1] * t),
        );
        let (bx, by) = (x >> 21, y >> 21);
        let Some(l) = [layer, layer + 1, layer - 1]
            .into_iter()
            .find(|&l| ground::walkable(map.nav_ground(bx, by, l)))
        else {
            continue;
        };
        let road = from_sim([0, 0, map.ground_z(x, y, l)])[2];
        let need = (road - car_z) / t;
        climb = Some(climb.map_or(need, |c| c.max(need)));
    }
    climb.unwrap_or(0.0).clamp(-1.0, 1.0)
}

/// Frame `frame` of the fire object at `pos`.
fn flames(
    style: &ppc_formats::style::Style,
    atlas: &SpriteAtlas,
    frame: usize,
    pos: [f32; 3],
) -> Option<SpriteInstance> {
    const FIRE: usize = 0x2e;
    // A pixel above what burns, so the flames win against its top.
    let pos = [pos[0], pos[1], pos[2] + 1.0];
    ppc_render::sprites::object_sprite(style, atlas, FIRE, frame, pos, 0.0).map(unlit)
}

/// A payphone, as the mission script makes one (GTA8.EXE's 0x76da0).
const OBJ_PHONE: usize = 0x28;

/// The map objects the weapons draw with.
const OBJ_SPLAT: usize = 0x0d;
const OBJ_BARRIER: usize = 0x18;
const OBJ_ROCKET: usize = 0x1f;
const OBJ_BULLET: usize = 0x4a;
const OBJ_FLAME: usize = 0x4b;

/// Scan the simulation map once for spaced streetlight positions along pavement
/// curbs bordering roads. Uses `SimMap` so the one-block-up ground types in
/// `.CMP` files are decoded accurately across Windy City, NYC, SANB, MIAMI,
/// and London.
fn scan_streetlights(map: &ppc_sim::map::SimMap) -> Vec<[f32; 3]> {
    use ppc_sim::map::ground;
    let mut out = Vec::new();
    let px = f32::from(BLOCK_PX);

    for by in 1..(MAP_DIM as i32 - 1) {
        for bx in 1..(MAP_DIM as i32 - 1) {
            // Evenly spaced along avenues & cross-streets without overcrowding.
            if (bx + by) % 4 != 0 {
                continue;
            }
            let Some(layer) = map.stand_layer(bx, by) else {
                continue;
            };
            if map.ground_type(bx, by, layer) != ground::PAVEMENT {
                continue;
            }
            let mut road_dir = [0.0_f32; 2];
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                if map.ground_type(bx + dx, by + dy, layer) == ground::ROAD {
                    road_dir = [dx as f32, dy as f32];
                    break;
                }
            }
            if road_dir != [0.0, 0.0] {
                let x = (bx as f32 + 0.5 + road_dir[0] * 0.42) * px;
                let y = (by as f32 + 0.5 + road_dir[1] * 0.42) * px;
                let world_z = layer as f32 * px;
                out.push([x, y, world_z]);
            }
        }
    }
    out
}

/// Behind everything: only visible past the map's edge.
pub const SKY: wgpu::Color = wgpu::Color {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 1.0,
};

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use ppc_assets::{Dataset, FsSource};
    use ppc_render::atmosphere::{TimeOfDay, Weather};
    use ppc_render::glam::Vec3;
    use ppc_render::offscreen::{OFFSCREEN_FORMAT, Offscreen};
    use ppc_sim::input::TickInput;

    /// Where the benchmarks look at Windy City, in blocks.
    const PLACES: [(i32, i32); 6] = [
        (100, 78),
        (115, 120),
        (100, 100),
        (120, 200),
        (90, 70),
        (30, 180),
    ];

    /// Windy City on a stormy night.
    fn windy_night(gpu: &Gpu, size: (u32, u32)) -> (crate::game::Game, Scene) {
        let dir = ppc_assets::find_windy_city_dir().expect("campaigns/windy_city/dist");
        let src = FsSource::new(dir);
        let sections = ppc_assets::level::sections(&src, Dataset::WindyCity).unwrap();
        let files = ppc_assets::level::find(&src, Dataset::WindyCity, sections[0].id).unwrap();
        let level = Level::load(&src, files).unwrap();
        let game = crate::game::Game::new(&level);
        let mut scene = Scene::new(
            gpu,
            OFFSCREEN_FORMAT,
            size,
            level,
            &game.world,
            HudFonts::default(),
            HudFilter::SmoothHd,
        );
        scene.atmosphere.time_of_day = TimeOfDay::Night;
        scene.atmosphere.weather = Weather::Storm;
        scene.atmosphere.weather_seed = 1;
        (game, scene)
    }

    /// The median CPU time of each part of a frame in the same places, in
    /// microseconds, and of a tick of the simulation. Nothing is sent to
    /// the GPU to draw.
    ///
    /// `cargo test --release -p ppc-app cpu_times -- --ignored --nocapture`
    #[test]
    #[ignore = "a benchmark"]
    fn frame_cpu_times() {
        const SIZE: (u32, u32) = (2560, 1600);
        const FRAMES: usize = 300;
        let gpu = pollster::block_on(Gpu::headless()).unwrap();
        let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1);
        let (mut game, mut scene) = windy_night(&gpu, SIZE);
        for (bx, by) in PLACES {
            game.world.put_in_car(0, bx, by, 0);
            let mut took = [const { Vec::new() }; 4];
            for _ in 0..400 {
                let start = std::time::Instant::now();
                game.advance(21_429, TickInput::default());
                took[0].push(start.elapsed());
            }
            let camera = Camera::top_down(game.frame().follow.pos + Vec3::Z * 512.0);
            for _ in 0..FRAMES {
                let start = std::time::Instant::now();
                scene.sync_lights(&game, &camera, 1.5);
                took[2].push(start.elapsed());
                let start = std::time::Instant::now();
                let extra = scene.game_sprites(&game);
                took[1].push(start.elapsed());
                let mut encoder = gpu.device.create_command_encoder(&Default::default());
                let start = std::time::Instant::now();
                scene.draw(
                    &gpu,
                    &mut encoder,
                    target.view(),
                    SIZE,
                    &camera,
                    1.5,
                    &extra,
                );
                took[3].push(start.elapsed());
                drop(encoder);
                // Sends the buffer writes, so they do not pile up.
                gpu.queue.submit([]);
                gpu.device
                    .poll(wgpu::PollType::wait_indefinitely())
                    .unwrap();
            }
            let [tick, sprites, lights, draw] = took.map(|mut t| {
                t.sort_unstable();
                t[t.len() / 2].as_secs_f64() * 1e6
            });
            println!(
                "{bx},{by}: tick {tick:.1}, sprites {sprites:.1}, lights {lights:.1}, \
                 draw {draw:.1} us; {} sprites drawn",
                scene.sprites.count()
            );
        }
    }

    /// Times what the game draws of Windy City on a stormy night, with its
    /// traffic, street lamps, reflections and bloom, and again without the
    /// shader lights. `FRAMES_OUT=<folder>` also saves each place's frame
    /// as raw RGBA, the same every run, to compare two builds exactly:
    ///
    /// `cargo test --release -p ppc-app frame_times -- --ignored --nocapture`
    #[test]
    #[ignore = "a benchmark: needs campaigns/windy_city/dist and a GPU"]
    fn enhanced_frame_times() {
        const SIZE: (u32, u32) = (2560, 1600);
        /// Frames between waits for the GPU, so it does not idle and slow.
        const BATCH: usize = 10;
        const ROUNDS: usize = 12;
        const SECONDS: f64 = 1.5;

        let gpu = pollster::block_on(Gpu::headless()).unwrap();
        let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1);
        let (mut game, mut scene) = windy_night(&gpu, SIZE);
        for (bx, by) in PLACES {
            game.world.put_in_car(0, bx, by, 0);
            // Some nine seconds, for the traffic to gather.
            for _ in 0..400 {
                game.advance(21_429, TickInput::default());
            }
            let eye = game.frame().follow.pos + Vec3::Z * 512.0;
            let camera = Camera::top_down(eye);
            scene.sync_lights(&game, &camera, SECONDS);
            let extra = scene.game_sprites(&game);
            let draw = |scene: &mut Scene| {
                let mut encoder = gpu.device.create_command_encoder(&Default::default());
                let view = target.view();
                scene.draw(&gpu, &mut encoder, view, SIZE, &camera, SECONDS, &extra);
                gpu.queue.submit([encoder.finish()]);
            };
            if let Some(out) = std::env::var_os("FRAMES_OUT") {
                draw(&mut scene);
                let file = std::path::Path::new(&out).join(format!("{bx}_{by}.rgba"));
                std::fs::write(file, target.read(&gpu)).unwrap();
            }
            let lit = scene.shader_lights.clone();
            let mut took = [Vec::new(), Vec::new()];
            for round in 0..=ROUNDS {
                for (lights, took) in [&lit[..], &[]].into_iter().zip(&mut took) {
                    scene.shader_lights = lights.to_vec();
                    let start = std::time::Instant::now();
                    for _ in 0..BATCH {
                        draw(&mut scene);
                    }
                    gpu.device
                        .poll(wgpu::PollType::wait_indefinitely())
                        .unwrap();
                    // The first round warms up.
                    if round > 0 {
                        took.push(start.elapsed().as_secs_f64() * 1e3 / BATCH as f64);
                    }
                }
            }
            let [all, none] = took.map(|mut t| {
                t.sort_by(f64::total_cmp);
                t[t.len() / 2]
            });
            println!(
                "{bx},{by}: {all:.3} ms a frame, {none:.3} without its {} lights",
                lit.len()
            );
        }
    }
}
