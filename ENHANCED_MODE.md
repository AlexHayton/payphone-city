# Enhanced Mode

Payphone City ships with two visual modes:

- **Classic** — exact 1997 palette-indexed output with no lighting, shadows, fog, weather, or post-processing. Used by headless verification tools (`ppc-tool`, `holecheck`) and available anytime in-game.
- **Enhanced** (default for interactive play) — a render-side visual pipeline adding dynamic time-of-day lighting, real-time building and entity shadows, dynamic headlights and streetlights, procedural surface micro-normals, car reflections, randomised weather, animated wet-road puddles with speed-scaled tyre splashes, leaves and grass kicked up off fields, and selective bloom.

## Design Constraints

Every feature in Enhanced Mode adheres to three strict constraints:

1. **Render-side only**: all visual state lives in `ppc-render` and `ppc-app`. `ppc-sim` is untouched, so simulation determinism, input recordings, replays, and oracle tests remain bit-identical regardless of visual settings.
2. **WebGL2 limits everywhere**: all GPU resources stay within `wgpu::Limits::downlevel_webgl2_defaults()` on native and web builds — no compute shaders, no fragment storage buffers, and all render/shadow/bloom targets remain `<= 2048 px`.
3. **Zero derived asset storage**: no pre-baked normal maps, reflection maps, or modified game textures are stored on disk. Surface micro-normals, environment reflections, puddles, ripples, and splashes are computed procedurally at runtime.

---

## Rendering Pipeline

When `VisualMode::Enhanced` is active, `Scene::render` (`crates/ppc-app/src/scene.rs`) executes the following passes each frame:

1. **Sun Shadow Pass** (`city_shadow.wgsl`)
   - Renders nearby city chunks into a `2048×2048` `Depth32Float` shadow map from a texel-snapped orthographic sun camera.
2. **Main Scene Pass** (targets an offscreen `Rgba8Unorm` buffer when bloom or SSR is enabled, or the swapchain directly otherwise)
   - **City geometry** (`city.wgsl`): directional sun/moon lighting, 4-tap PCF building shadows, baked street-canyon AO, runtime micro-normals, wet-road puddles & raindrop ripples, up to 24 dynamic shader lights with heightmap building shadows and analytic headlight occluder shadows, drifting mist, and ACES filmic tonemapping.
   - **Sprites & entity shadows** (`sprites.wgsl`): pedestrians, vehicles, props, and ground shadows with dynamic lighting, car clearcoat & pseudo-reflections, and unlit emitters (fires, blasts, arrows, shots).
   - **Additive light splats** (`lights.wgsl`): heightmap-occluded headlamp bulb glints, gentle streetlight pools, traffic-light halos, siren strobes, fires, and explosions.
   - When **Screen-Space Reflections** are active (`reflections` enabled and `wetness > 0.14` during Rain/Storm), city, sprites, and lights render with MRT into an additional `Rgba8Unorm` G-buffer (16-bit encoded linear depth, puddle mask, fog visibility) with the depth buffer preserved.
   - **Screen-Space Reflections Pass** (`ssr.wgsl`, when SSR is active): raymarches reflected world rays from wet puddles against the G-buffer depth to reflect surrounding buildings, streetlights, cars, fires, and neon onto rippled water pools, followed by a depth-tested **Weather Pass** (`splash.wgsl`, `rain.wgsl`).
   - **Foliage debris** (`foliage.wgsl`): depth-tested leaves, grass clippings and dirt puffs thrown up by cars on fields, drawn just before the weather effects in the same pass.
   - **Weather effects** (`splash.wgsl`, `rain.wgsl`): depth-tested dynamic puddle splashes kicked up by moving cars, followed by 3D parallax rain streaks (drawn inline in the main pass when SSR is inactive, or in the follow-up weather pass after SSR).
3. **Post-Processing Pass** (`post.wgsl`, when `bloom` is enabled)
   - Quarter-resolution bright-pass extraction → horizontal & vertical 9-tap separable Gaussian blur → dark-preserving `soft_clip` composite onto the swapchain.
4. **HUD & Debug Overlay**
   - Drawn directly onto the swapchain *after* post-processing so HUD typography, radar/arrows, and egui controls remain razor-sharp.

---

## Atmosphere & Time of Day

Implemented in `crates/ppc-render/src/atmosphere.rs`.

### Time-of-Day Presets & Cycle

`TimeOfDay` provides five lighting presets plus an automatic cycle:

| Preset | Clock | Look |
| --- | --- | --- |
| **Sunrise** | `06:30` | Low eastern sun casting long westward shadows, rosy-peach sunlight, cool lavender ambient shadows, soft dawn haze, streetlights/headlights winding down (`night_factor: 0.42`). |
| **Day** | `12:00` | Crisp high sun, clean contrast, neutral daylight shadows (`night_factor: 0.05`). |
| **Golden Hour** | `18:00` | Low western sun casting long warm shadows, rich amber sunlight, cool-violet shadow fill (`night_factor: 0.38`). |
| **Dusk** | `21:00` | Deep twilight with warm horizon haze, cool shadows, and active street/vehicle lights (`night_factor: 0.80`). |
| **Night** | `02:00` | Cool moonlit ambient, deep blue shadows, full headlight and streetlight intensity (`night_factor: 1.0`). |
| **Cycle** *(default)* | Continuous | Smoothstep-interpolated 10-minute full cycle (`DAY_CYCLE_SECONDS = 600.0`, 2 minutes per stage) through `Day -> Golden Hour -> Dusk -> Night -> Sunrise -> Day`. |

An optional `time_override` (`0.0..=24.0` hours) evaluates the exact same 5-knot smoothstep curve continuously across midnight via `AtmosphereFrame::from_hours`.

### Tonemapping & Drifting Mist

- **ACES filmic tonemapping** (`tonemap_aces` in `city.wgsl` and `sprites.wgsl`) compresses bright highlights without lifting dark asphalt values.
- **Drifting mist** (`drifting_fog` in `city.wgsl`) uses two animated octaves of procedural value noise moving slowly through street canyons. Mist is completely disabled in `Weather::Clear` (`fog_density == 0.0`) so clear daylight and night streets stay crisp.

---

## Shadows & Ambient Occlusion

### Real-Time Building Shadows

- `sun_view_proj` builds an orthographic light matrix centred on the camera's ground focus `(camera.eye.x, camera.eye.y, 128.0)` and snapped to shadow-map texel increments in light view space to eliminate shimmering during scrolling.
- Coverage scales with camera height (`(camera.eye.z * 1.85 + 360.0).clamp(1152.0, 2304.0)`), quantised in 256 px steps so texel size stays stable during speed-zoom.
- The shadow camera sits `half_extent + 1400.0` units back along `sun_dir` (`far = light_dist * 2.0 + 800.0`) so tall skyscrapers on the sunward edge of the screen are never clipped by the near plane at high-speed zoom.
- Depth bias scales dynamically (`3.8 / depth_span`) to keep a constant world-space bias across zoom levels.
- `sample_shadow` evaluates 4-tap PCF via `textureSampleCompareLevel` with a 6% soft border fade at the shadow-map UV edges.

### Baked Street-Canyon AO

- During mesh construction (`crates/ppc-render/src/city_mesh.rs`), each lid and wall vertex samples neighbouring column heights to compute corner and wall-base ambient occlusion.
- The 6-bit AO value is packed into the upper 6 bits of `CityVertex::attr[2]`, preserving the lower 2 bits for lid palette remaps without increasing vertex size (12 bytes/vertex).

### Dynamic Entity Shadows & Headlight Shadow Wedges

- **Ground shadows (`FLAG_SHADOW`)**: pedestrians, vehicles, tree canopies, crates, upright cones, barricades, barrels, and upright bins project ground shadows via `Scene::entity_shadow_offset` (`crates/ppc-app/src/scene.rs`). By day they align with `sun_dir`; at night they project away from approaching car headlights or the nearest kerb streetlight.
- **Headlight occluders**: up to 48 nearby circular occluders (`MAX_OCCLUDERS = 48`) — including the player, pedestrians, traffic/parked cars, crates, upright cones, barricades, barrels, upright bins, payphones, and pre-scanned static street props — are gathered each frame. `AtmosphereResources::prepare` uploads only the lights that reach the view, and with each headlight the occluders that can stand in its beam (`ShaderLight::beam_casters`, `MAX_BEAM_CASTERS`), so a lit pixel tests a few rather than all 48. Inside `city.wgsl`, `headlight_occluder_vis` casts soft perspective shadow wedges behind each occluder inside car headlight cones.

---

## Dynamic Lighting

Implemented across `crates/ppc-render/src/lights.rs`, `crates/ppc-render/src/shaders/lights.wgsl`, `city.wgsl`, `sprites.wgsl`, and `crates/ppc-app/src/scene.rs`.

### Two-Tier Architecture

1. **Direct Shader Lights (`MAX_SHADER_LIGHTS = 24`)**: priority-scored by distance and importance (player headlights, sirens, fires, traffic headlights, streetlights), evaluated directly as `albedo * light` diffuse + wet specular in `city.wgsl` and `sprites.wgsl`. Supports both omnidirectional point lights and directional spotlights (`ShaderLight::spot`). A 32×32 grid (`LightGrid` in `atmosphere.rs`), laid each frame over the ground in view that the lights reach, holds a bit for each light that may reach the cell; `city.wgsl` tries only those for a pixel (`lights_at`), as trying all 24 cost more than lighting it.
2. **Additive Light Splats (`LightRenderer`)**: instanced world-space quads for crisp headlamp bulb glints, subtle mist scatter, streetlight ground pools, traffic-signal halos, fire flicker, and explosion flashes.

### Heightmap Building Occlusion

- On level load, `build_heightmap` extracts a `256×256` `R8Uint` texture (64 KB) storing each column's height in blocks.
- Both `city.wgsl` (`light_visibility`, 6-step raymarch) and `lights.wgsl` (10-step raymarch) march from the light origin to each fragment against the heightmap so streetlights, headlights, and sirens clip cleanly around building corners rather than bleeding through walls.

### Light Sources

- **Vehicle Headlights**: active on driven vehicles (`(!c.abandoned || c.driver) && !c.wrecked`) when dusk/night/rain raises `lamp_gain`. Uses a true directional `ShaderLight::spot` (with per-car self-illumination exclusion in `sprites.wgsl`) paired with a procedural `128×128` `R8Unorm` twin-beam automotive headlight gobo texture in `lights.wgsl` (focused twin halogen cores, wider low-beam spill, lens flare, and subtle fluted glass ribbing). Opaque car pixels write `1` to the `Depth24PlusStencil8` stencil buffer and headlight cones test `stencil == 0`, so beams stay tucked at the car's front bumper and are pixel-perfectly obscured by the car's own sprite with zero bleed onto the bonnet. Parked, abandoned, and wrecked cars keep headlights off.
- **Kerb Streetlights**: `scan_streetlights` inspects `SimMap::stand_layer` and `SimMap::ground_type` to automatically place lights along pavement/road kerb edges (e.g. 1,629 kerb streetlights in Windy City).
- **Emergency Sirens, Traffic Lights, Fires & Weapons**: alternating red/blue police and ambulance strobes, live traffic-light halos (`game.lamps()`), flickering vehicle/ground fires, explosion flashes, and low-intensity weapon projectile flashes (bullets, rockets, flames).

---

## Surface Detail & Vehicle Finish

- **Runtime Micro-Normals (`city.wgsl`)**: `perturbed_normal` computes 4-tap luminance gradients directly from the 8-bit tile atlas (soft-clamped so painted road lines do not emboss harshly), perturbing wall and lid normals so brickwork, windows, and tarmac catch raking sun and dynamic light.
- **Car Body Finish (`sprites.wgsl`, `FLAG_CAR = 4`)**: combines a curved procedural car-body normal with subtle sprite micro-normals, a world-scrolling pseudo environment reflection map, a restrained sun clearcoat highlight, and specular glints from nearby streetlights and headlights.

---

## Dynamic Weather, Puddles & Tyre Splashes

Implemented in `crates/ppc-render/src/atmosphere.rs`, `crates/ppc-render/src/weather.rs`, `city_mesh.rs`, `city.wgsl`, `rain.wgsl`, and `splash.wgsl`.

### Weather Modes

| Mode | Behaviour |
| --- | --- |
| **Clear** | Dry streets, no mist, no rain, no puddles. |
| **Misty** | Patchy low-lying drifting street mist, no rain or puddles. |
| **Rain** | Steady 3D rain streaks, wet asphalt, reflective puddles with raindrop ripples, overcast sun softening. |
| **Storm** | Heavy wind-driven rain, drenched streets, expanding puddles, and irregular double-flash lightning. |
| **Dynamic** *(default)* | Markov chain (`splitmix64`, seeded from `web_time::SystemTime` on launch and reseeded by `restart_weather` at every level load) that always starts in `Clear`, for at least five minutes. Spell lengths are a minimum plus an exponential wait, so a change cannot be timed: `Clear` 3–60 min (18 on average), `Misty` and `Storm` 2.5–12 min, `Rain` 3–20 min. `Misty`, `Rain` and `Storm` are separate events: each mostly comes out of `Clear` and clears up again, so mist is no sign of rain; only rain and storms now and then turn into each other. Transitions crossfade over a random 12–45 s with asymmetric drying so streets remain wet and glossy for a while after rain stops. |

Storm lightning uses a seeded slot hash (`storm_lightning`) so flashes occur at unpredictable intervals and strengths with occasional secondary re-strikes, scaled smoothly by `storm_weight`.

### 3D Parallax Rain (`rain.wgsl`)

- Drawn with zero vertex buffers (`pass.draw(0..6, 0..drop_count)`, up to 900 streaks) in a looping 3D camera-relative volume.
- Depth-tested against city geometry (`LessEqual`, depth write disabled) and tinted by time-of-day lighting and lightning flashes.

### Procedural Puddles, Raindrop Ripples & Screen-Space Reflections (`city_mesh.rs`, `city.wgsl`, `ssr.wgsl`)

- **Paved streets only**: `city_mesh.rs` sets `flags::PUDDLE` (`1 << 2` in `attr[3]`) only on flat (`slope == 0`), non-flat-block lids whose surface above is `GroundType::Road` or `GroundType::Pavement` — excluding grassy `Field` areas, trees, water, ramps, and rooftops. `city.wgsl` also applies a green-chroma guard so grassy verges painted onto pavement tiles stay dry.
- **Rain-gated growth**: puddles are gated by `smoothstep(0.14, 0.42, wetness)`, so `Clear` and `Misty` remain puddle-free and pools form smoothly as weather transitions from `Misty -> Rain`, expanding toward `Storm` and shrinking as streets dry.
- **Sky reflections & ripples**: puddles reflect the overhead sky colour (with drifting cloud variation, shadow/AO modulation, and lightning flashes) and animate two overlapping layers of expanding concentric raindrop rings (`rain_ripples`) whenever `rain_intensity > 0`.
- **Screen-space reflections (`ssr.wgsl`)**: whenever `wetness > 0.14` and `reflections` is enabled, an MRT G-buffer captures 16-bit linear depth (with virtual 3D height for cars, pedestrians, fires, and explosions), the puddle mask, and fog visibility. A WebGL2-safe fullscreen pass (`textureLoad` + `textureSampleLevel`) perturbs water normals by the live raindrop ripples, raymarches reflected rays with binary-search refinement, and blends 5-tap filtered reflections of nearby buildings, lights, and vehicles over the puddle sky fallback.

### Speed-Scaled Tyre Splashes (`weather.rs`, `splash.wgsl`, `scene.rs`, `game.rs`)

- `weather::puddle_at(x, y, wetness)` mirrors `city.wgsl`'s procedural puddle field on the CPU, and `Scene::sync_lights` verifies each vehicle is on `ROAD` or `PAVEMENT` ground, ensuring splashes fire only when tyres actually roll through visible puddles.
- Both the player's car (`Game::player_car_vel_xy`) and nearby traffic cars (`TrafficCar::vel_xy`) emit up to 512 instanced 3D water particles combining feathery mist plumes and velocity-stretched water droplets under gravity and air drag.
- Emission rate, outward spray velocity, vertical arc height, droplet stretch, plume size, and opacity all scale dynamically with vehicle speed (silent below ~38 px/s, rising to twin rooster-tails at high speed).

### Kicked-Up Leaves & Grass (`foliage.rs`, `foliage.wgsl`, `scene.rs`)

- Kept separate from the weather renderer: it runs in every weather. `Scene::sync_lights` collects the player's car and nearby traffic whose block is `FIELD` ground and passes them to `FoliageRenderer::prepare`.
- Above ~50 px/s, mostly the rear tyres throw a rooster tail (up to 384 instanced particles) of thin grass clippings, tumbling leaves that flip edge-on as they flutter and drift down under a capped sink rate, and soft dirt puffs. Rate, throw speed and arc height scale with speed.
- Leaves and clippings use a small palette of greens with a few dry and autumn leaves, dimmed for night and lit by lightning. They settle on the grass and fade where they land. Wet ground (`wetness`) suppresses the dust puffs.

---

## Post-Processing

Implemented in `crates/ppc-render/src/post.rs` and `crates/ppc-render/src/shaders/post.wgsl`.

- **Selective Bloom**: extracts bright pixels (`luma > 0.72`) into a quarter-resolution texture (`<= 512 px`), applies a separable 9-tap Gaussian blur (horizontal then vertical), and blends the glow back over the scene.
- **Dark-Preserving Composite**: uses a shoulder-only `soft_clip` curve that is strictly identity below `0.85`, preserving deep night shadows and rich asphalt contrast without washing out dark tones.

---

## Debug UI Controls

Press `` ` `` (backtick) in-game to open the debug overlay and expand the **atmosphere** section (`crates/ppc-app/src/overlay.rs`):

- **Live readout**: shows the current 24-hour clock, time-of-day stage, and active weather state (including `A -> B` transitions).
- **Mode**: switch instantaneously between `Classic` and `Enhanced`.
- **Time**: pick a preset (`Sunrise`, `Day`, `Golden Hour`, `Dusk`, `Night`, `Cycle`) or scrub continuously with the `00:00`–`24:00` **time of day** slider.
- **Weather**: pick a preset (`Clear`, `Misty`, `Rain`, `Storm`, `Dynamic`) or scrub continuously with the `Clear`–`Storm` **weather blend** slider.
- **Feature toggles**: independently toggle `shadows`, `canyon AO`, `reflections`, `lights`, `micro normals`, and `bloom`.

---

## Source File Map

| File | Role |
| --- | --- |
| `crates/ppc-render/src/atmosphere.rs` | `VisualMode`, `TimeOfDay`, `Weather`, Markov dynamic weather, clock/hour evaluation, sun shadow matrix, `AtmosphereUniform` & GPU resources. |
| `crates/ppc-render/src/city_mesh.rs` | Baked 6-bit street-canyon AO in `attr[2]` and `flags::PUDDLE` tagging on paved lids in `attr[3]`. |
| `crates/ppc-render/src/city.rs` | Shadow pass chunk culling and atmosphere bind-group wiring. |
| `crates/ppc-render/src/shaders/city_shadow.wgsl` | Depth-only sun shadow pass vertex/fragment shader. |
| `crates/ppc-render/src/shaders/city.wgsl` | Main city lighting, PCF shadows, canyon AO, micro-normals, puddles & raindrop ripples, 24 shader lights, headlight occluder shadows, drifting mist, ACES tonemapping. |
| `crates/ppc-render/src/sprites.rs` & `shaders/sprites.wgsl` | Sprite lighting, `FLAG_SHADOW` / `FLAG_UNLIT` / `FLAG_CAR`, curved car normals, pseudo-reflections, and clearcoat. |
| `crates/ppc-render/src/lights.rs` & `shaders/lights.wgsl` | `256×256` city heightmap builder and instanced heightmap-occluded additive light splats. |
| `crates/ppc-render/src/weather.rs`, `shaders/rain.wgsl`, `shaders/splash.wgsl` | Procedural 3D parallax rain, CPU `puddle_at` query, and speed-scaled instanced tyre splash particle system. |
| `crates/ppc-render/src/foliage.rs`, `shaders/foliage.wgsl` | Speed-scaled leaves, grass clippings and dirt puffs kicked up by cars driving across fields. |
| `crates/ppc-render/src/post.rs`, `shaders/post.wgsl` & `shaders/ssr.wgsl` | Offscreen scene & G-buffer targets, puddle screen-space reflections, quarter-res selective bloom, separable Gaussian blur, and dark-preserving composite. |
| `crates/ppc-app/src/scene.rs` | Kerb streetlight scanner, light/occluder/splash-car gathering, dynamic entity shadow projection, and frame pass orchestration. |
| `crates/ppc-app/src/game.rs` | Render-only vehicle driver status (`has_driver`) and horizontal velocities (`vel_xy`, `player_car_vel_xy`). |
| `crates/ppc-app/src/overlay.rs` | Backtick debug UI controls and session-seeded `weather_seed` initialisation. |
