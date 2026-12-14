//! Atmosphere, time-of-day lighting, height/distance fog, and real-time sun
//! shadow mapping.
//!
//! Render-side only (Principle 4): none of this is visible to `ppc-sim`, so
//! simulation determinism, replays, and oracle tests are unaffected.
//!
//! All GPU resources stay within `wgpu::Limits::downlevel_webgl2_defaults()`:
//! one small uniform buffer and one `Depth32Float` shadow map (`<= 2048px`)
//! with a comparison sampler.

use glam::{Mat4, Vec2, Vec3};
use ppc_formats::cmp::MAP_DIM;

use crate::camera::{Camera, Frustum};
use crate::city::SHADOW_DEPTH_FORMAT;

/// Default shadow resolution for the portable rendering path.
pub const SHADOW_MAP_SIZE: u32 = 2048;

/// Duration of one full day/night cycle in seconds (10 minutes).
pub const DAY_CYCLE_SECONDS: f64 = 600.0;

/// The player's effects setting for the enhanced look. Mist, puddles and
/// sun shadows stay at every level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EffectsQuality {
    /// No dynamic lights (nor the shadows they cast).
    Low,
    /// Dynamic lights and their shadows; no screen-space reflections.
    Medium,
    /// Everything, screen-space reflections included.
    #[default]
    High,
}

impl EffectsQuality {
    fn shadow_resolution(self, limit: u32) -> u32 {
        if self != Self::Low && limit >= 4096 {
            4096
        } else {
            SHADOW_MAP_SIZE
        }
    }

    pub const ALL: [Self; 3] = [Self::Low, Self::Medium, Self::High];

    pub fn name(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
        }
    }

    /// The stored number: 0 low, 1 medium, 2 high.
    pub fn index(self) -> u8 {
        self as u8
    }

    pub fn from_index(i: u8) -> Option<Self> {
        Self::ALL.get(usize::from(i)).copied()
    }
}

/// Top-level visual style toggle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VisualMode {
    /// Exact original 1997 palette output (no lighting, fog, or dynamic shadows).
    #[default]
    Classic,
    /// Directional sun, real-time building shadows, entity shadows, canyon AO,
    /// and height/distance fog.
    Enhanced,
}

impl VisualMode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Classic => "Classic",
            Self::Enhanced => "Enhanced",
        }
    }
}

/// Time-of-day lighting presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TimeOfDay {
    /// Low rosy-gold morning sun rising in the east with cool lavender shadows.
    Sunrise,
    /// Crisp afternoon sun with clean contrast.
    #[default]
    Day,
    /// Low warm sun casting long shadows across the streets.
    GoldenHour,
    /// Deep twilight with cool-violet shadows and warm horizon haze.
    Dusk,
    /// Cool moonlit night with moody blue street fog.
    Night,
    /// Smoothly cycles through all times of day.
    Cycle,
}

impl TimeOfDay {
    pub const ALL: [Self; 6] = [
        Self::Sunrise,
        Self::Day,
        Self::GoldenHour,
        Self::Dusk,
        Self::Night,
        Self::Cycle,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Sunrise => "Sunrise",
            Self::Day => "Day",
            Self::GoldenHour => "Golden Hour",
            Self::Dusk => "Dusk",
            Self::Night => "Night",
            Self::Cycle => "Cycle",
        }
    }
}

/// Maximum dynamic lights evaluated directly in `city.wgsl` / `sprites.wgsl`
/// (true `albedo * light` illumination for headlights, streetlights, sirens,
/// fires, and wet-road specular).
pub const MAX_SHADER_LIGHTS: usize = 24;

/// Maximum nearby pedestrians, vehicles, and street props casting analytic
/// shadows inside car headlight beams.
pub const MAX_OCCLUDERS: usize = 48;

/// Room in the uniform for every headlight's own list of the occluders in
/// its beam ([`ShaderLight::beam_casters`]). Busy streets need about 20.
pub const MAX_BEAM_CASTERS: usize = 192;

/// Cells along each side of the light grid ([`LightGrid`]). `city.wgsl` has
/// the same number.
pub const LIGHT_GRID: usize = 32;

/// One dynamic circular shadow caster (pedestrian or vehicle) for headlight beams.
#[derive(Debug, Clone, Copy, Default)]
pub struct LightOccluder {
    pub pos: [f32; 3],
    pub radius: f32,
}

/// One dynamic point or spotlight evaluated in the city & sprite fragment shaders.
#[derive(Debug, Clone, Copy, Default)]
pub struct ShaderLight {
    pub pos: [f32; 3],
    pub radius: f32,
    pub color: [f32; 3],
    pub intensity: f32,
    /// `xy`: forward 2D unit direction; `z`: `cos(half_angle)` (`<= -1.0` for
    /// omnidirectional point light); `w`: cone edge softness.
    pub dir_cone: [f32; 4],
}

impl ShaderLight {
    pub fn point(pos: [f32; 3], radius: f32, color: [f32; 3], intensity: f32) -> Self {
        Self {
            pos,
            radius,
            color,
            intensity,
            dir_cone: [0.0, -1.0, -2.0, 0.0],
        }
    }

    pub fn spot(
        pos: [f32; 3],
        radius: f32,
        color: [f32; 3],
        intensity: f32,
        dir: [f32; 2],
        cos_half_angle: f32,
        softness: f32,
    ) -> Self {
        Self {
            pos,
            radius,
            color,
            intensity,
            dir_cone: [dir[0], dir[1], cos_half_angle, softness],
        }
    }

    fn is_spot(&self) -> bool {
        self.dir_cone[2] > -0.99
    }

    /// Whether any of the ground from `min` to `max` may be in its light.
    fn reaches(&self, min: Vec2, max: Vec2) -> bool {
        // Pixels: more than the GPU's rounding can differ.
        const SLACK: f32 = 1.0;
        let at = Vec2::new(self.pos[0], self.pos[1]);
        let reach = self.radius.max(1.0) + SLACK;
        if at.distance_squared(at.clamp(min, max)) > reach * reach {
            return false;
        }
        if !self.is_spot() {
            return true;
        }
        // How far the middle is outside the line the light ends at, which
        // as in the shader is `softness` (at least 0.08) past the cone.
        let [fx, fy, cos_half, soft] = self.dir_cone;
        let cos = (cos_half - soft.max(0.08)).clamp(-1.0, 1.0);
        let sin = (1.0 - cos * cos).sqrt();
        let to = (min + max) * 0.5 - at;
        let (ahead, aside) = (to.x * fx + to.y * fy, (to.x * fy - to.y * fx).abs());
        aside * cos - ahead * sin <= min.distance(max) * 0.5 + SLACK
    }

    /// The occluders that can shade any part of this spotlight's beam, in
    /// order. `headlight_occluder_vis` in `city.wgsl` tests a pixel against
    /// these alone, so what is left out must be out of its reach: nearer
    /// than 18 px, past the radius, or beside the cone.
    fn beam_casters<'a>(
        &self,
        occluders: &'a [LightOccluder],
    ) -> impl Iterator<Item = &'a LightOccluder> {
        // As the shader: a shadow's edge is up to 1.55 radii out, and the
        // cone fades out `softness` (at least 0.08) past its edge.
        const WIDEST: f32 = 1.55;
        const SLACK: f32 = 0.01;
        let [fx, fy, cos_half, soft] = self.dir_cone;
        let half = (cos_half - soft.max(0.08)).clamp(-1.0, 1.0).acos();
        let (x, y, reach) = (self.pos[0], self.pos[1], self.radius.max(1.0));
        occluders.iter().filter(move |o| {
            let (dx, dy) = (o.pos[0] - x, o.pos[1] - y);
            let d = dx.hypot(dy);
            let wide = o.radius * WIDEST;
            if d <= 18.0 || d > reach.hypot(wide) + 1.0 {
                return false;
            }
            let off = ((dx * fx + dy * fy) / d).clamp(-1.0, 1.0).acos();
            off <= half + (wide / d).min(1.0).asin() + SLACK
        })
    }
}

/// Which lights may reach each part of the picture, so that `city.wgsl` tries
/// those alone for a pixel: trying all 24 costs more than lighting it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LightGrid {
    /// `xy`: its corner, in map pixels; `zw`: cells to a map pixel.
    at: [f32; 4],
    /// Row by row, a bit for each light. Nothing outside the grid is lit.
    cells: [[u32; 4]; LIGHT_GRID * LIGHT_GRID / 4],
}

impl LightGrid {
    const DARK: Self = LightGrid {
        at: [0.0; 4],
        cells: [[0; 4]; LIGHT_GRID * LIGHT_GRID / 4],
    };

    /// Over as much of `view` (the corners of the ground in the picture, if
    /// it has any) as `lights` reach.
    fn new(lights: &[ShaderLight], view: Option<(Vec2, Vec2)>) -> Self {
        let around = |l: &ShaderLight| {
            let (at, r) = (Vec2::new(l.pos[0], l.pos[1]), l.radius.max(1.0) + 1.0);
            (at - r, at + r)
        };
        let Some((mut min, mut max)) = lights
            .iter()
            .map(around)
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
        else {
            return Self::DARK;
        };
        if let Some(view) = view {
            min = min.max(view.0);
            max = max.min(view.1);
        }
        if min.cmpge(max).any() {
            return Self::DARK;
        }
        let n = LIGHT_GRID as f32;
        let cell = (max - min) / n;
        let mut grid = Self::DARK;
        grid.at = [min.x, min.y, 1.0 / cell.x, 1.0 / cell.y];
        for (i, l) in lights.iter().enumerate() {
            let (from, to) = around(l);
            let first = ((from - min) / cell)
                .floor()
                .clamp(Vec2::ZERO, Vec2::splat(n));
            let end = ((to - min) / cell).ceil().clamp(Vec2::ZERO, Vec2::splat(n));
            for y in first.y as usize..end.y as usize {
                for x in first.x as usize..end.x as usize {
                    let corner = min + cell * Vec2::new(x as f32, y as f32);
                    if l.reaches(corner, corner + cell) {
                        let at = y * LIGHT_GRID + x;
                        grid.cells[at / 4][at % 4] |= 1 << i;
                    }
                }
            }
        }
        grid
    }
}

/// The corners of the map that `camera` can see anything above, with a
/// little to spare, unless it looks over the horizon.
fn ground_in_view(camera: &Camera, aspect: f32) -> Option<(Vec2, Vec2)> {
    const MARGIN: f32 = 2.0;
    // What is above the ground is seen between the eye and the ground
    // behind it.
    let eye = camera.eye.truncate();
    let mut seen = (eye, eye);
    for ndc in [[-1.0, -1.0], [1.0, -1.0], [-1.0, 1.0], [1.0, 1.0]] {
        let at = camera.ray_to_plane(aspect, ndc, 0.0)?.truncate();
        seen = (seen.0.min(at), seen.1.max(at));
    }
    Some((seen.0 - MARGIN, seen.1 + MARGIN))
}

/// Weather conditions controlling visible drifting street mist, rain, wet
/// asphalt puddles, and lightning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Weather {
    /// Crisp, clear air with no fog veil or rain.
    #[default]
    Clear,
    /// Light, patchy low-lying mist drifting through street canyons.
    Misty,
    /// Steady rainfall with wet streets and puddle reflections.
    Rain,
    /// Heavy thunderstorm with driving rain, drenched streets, and lightning.
    Storm,
    /// Unpredictable weather that randomly shifts between conditions over time.
    Dynamic,
}

impl Weather {
    pub const ALL: [Self; 5] = [
        Self::Clear,
        Self::Misty,
        Self::Rain,
        Self::Storm,
        Self::Dynamic,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Clear => "Clear",
            Self::Misty => "Misty",
            Self::Rain => "Rain",
            Self::Storm => "Storm",
            Self::Dynamic => "Dynamic",
        }
    }

    pub fn fog_amount(self) -> f32 {
        match self {
            Self::Clear | Self::Dynamic => 0.0,
            Self::Misty => 0.55,
            Self::Rain => 0.25,
            Self::Storm => 0.45,
        }
    }

    pub fn wetness(self) -> f32 {
        match self {
            Self::Clear | Self::Dynamic => 0.0,
            Self::Misty => 0.12,
            Self::Rain => 0.85,
            Self::Storm => 1.0,
        }
    }

    pub fn rain_intensity(self) -> f32 {
        match self {
            Self::Clear | Self::Misty | Self::Dynamic => 0.0,
            Self::Rain => 0.72,
            Self::Storm => 1.0,
        }
    }

    pub fn wind(self) -> f32 {
        match self {
            Self::Clear | Self::Dynamic => 0.0,
            Self::Misty => 0.2,
            Self::Rain => 0.75,
            Self::Storm => 1.35,
        }
    }
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn rand_f32(state: &mut u64) -> f32 {
    ((splitmix64(state) >> 40) as f32) * (1.0 / (1u32 << 24) as f32)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// What follows `current`. Mist, rain and storms are separate events: each
/// mostly comes out of clear weather and clears up again, so mist is no sign
/// of rain. Only rain and storms now and then turn into each other.
fn pick_next_weather(current: Weather, rng: &mut u64) -> Weather {
    // Chances of Clear, Misty and Rain; the rest is Storm's.
    let [clear, misty, rain] = match current {
        Weather::Clear => [0.0, 0.45, 0.43],
        Weather::Misty => [0.92, 0.0, 0.06],
        Weather::Rain => [0.80, 0.04, 0.0],
        Weather::Storm => [0.60, 0.04, 0.36],
        Weather::Dynamic => [1.0, 0.0, 0.0],
    };
    let r = rand_f32(rng);
    if r < clear {
        Weather::Clear
    } else if r < clear + misty {
        Weather::Misty
    } else if r < clear + misty + rain {
        Weather::Rain
    } else {
        Weather::Storm
    }
}

/// A spell's length in seconds: `least`, plus an exponential wait averaging
/// `extra`, up to `most`. However long a spell has lasted, the chance of it
/// ending in the next minute is the same, so the change cannot be timed.
fn spell(least: f64, extra: f64, most: f64, rng: &mut u64) -> f64 {
    let u = f64::from(rand_f32(rng));
    (least - extra * (1.0 - u).ln()).min(most)
}

/// The clear spell a level opens with.
fn opening_spell(rng: &mut u64) -> f64 {
    spell(300.0, 360.0, 1800.0, rng)
}

fn weather_episode_duration(w: Weather, rng: &mut u64) -> f64 {
    match w {
        Weather::Clear | Weather::Dynamic => spell(180.0, 900.0, 3600.0, rng),
        Weather::Misty => spell(150.0, 180.0, 720.0, rng),
        Weather::Rain => spell(180.0, 300.0, 1200.0, rng),
        Weather::Storm => spell(150.0, 180.0, 720.0, rng),
    }
}

/// Seconds a spell takes to fade into the next: a sudden change or a slow one.
fn transition_duration(rng: &mut u64) -> f64 {
    12.0 + 33.0 * f64::from(rand_f32(rng))
}

struct WeatherSample {
    fog: f32,
    wetness: f32,
    rain_intensity: f32,
    wind: f32,
    storm_weight: f32,
    current: Weather,
    transition_to: Option<Weather>,
    /// Continuous `0.0..=3.0` position across `Clear..Misty..Rain..Storm`.
    slider_pos: f32,
}

fn weather_index(w: Weather) -> f32 {
    match w {
        Weather::Clear | Weather::Dynamic => 0.0,
        Weather::Misty => 1.0,
        Weather::Rain => 2.0,
        Weather::Storm => 3.0,
    }
}

fn evaluate_weather_continuous(value: f32) -> WeatherSample {
    const PRESETS: [Weather; 4] = [
        Weather::Clear,
        Weather::Misty,
        Weather::Rain,
        Weather::Storm,
    ];
    let v = value.clamp(0.0, 3.0);
    let idx = (v.floor() as usize).min(2);
    let frac = v - idx as f32;
    let a = PRESETS[idx];
    let b = PRESETS[idx + 1];
    let s = smoothstep(0.0, 1.0, frac);
    let lerp = |x: f32, y: f32, f: f32| x + (y - x) * f;
    let a_storm = if a == Weather::Storm { 1.0 } else { 0.0 };
    let b_storm = if b == Weather::Storm { 1.0 } else { 0.0 };
    let (current, transition_to) = if frac < 0.02 {
        (a, None)
    } else if frac > 0.98 {
        (b, None)
    } else {
        (a, Some(b))
    };
    WeatherSample {
        fog: lerp(a.fog_amount(), b.fog_amount(), s),
        wetness: lerp(a.wetness(), b.wetness(), s),
        rain_intensity: lerp(a.rain_intensity(), b.rain_intensity(), s),
        wind: lerp(a.wind(), b.wind(), s),
        storm_weight: lerp(a_storm, b_storm, s),
        current,
        transition_to,
        slider_pos: v,
    }
}

fn evaluate_weather(
    weather: Weather,
    weather_override: Option<f32>,
    seed: u64,
    seconds: f64,
) -> WeatherSample {
    if let Some(v) = weather_override {
        return evaluate_weather_continuous(v);
    }
    if weather != Weather::Dynamic {
        return WeatherSample {
            fog: weather.fog_amount(),
            wetness: weather.wetness(),
            rain_intensity: weather.rain_intensity(),
            wind: weather.wind(),
            storm_weight: if weather == Weather::Storm { 1.0 } else { 0.0 },
            current: weather,
            transition_to: None,
            slider_pos: weather_index(weather),
        };
    }

    let t = seconds.max(0.0);
    let mut rng = seed ^ 0xA5A5_5A5A_1997_2026;
    let mut cur = Weather::Clear;
    let mut dur = opening_spell(&mut rng);
    let mut fade = transition_duration(&mut rng);
    let mut next = pick_next_weather(cur, &mut rng);
    let mut elapsed = 0.0;

    while elapsed + dur <= t {
        elapsed += dur;
        cur = next;
        dur = weather_episode_duration(cur, &mut rng);
        fade = transition_duration(&mut rng);
        next = pick_next_weather(cur, &mut rng);
    }

    let local = t - elapsed;
    let fade_start = (dur - fade).max(0.0);
    if local <= fade_start {
        return WeatherSample {
            fog: cur.fog_amount(),
            wetness: cur.wetness(),
            rain_intensity: cur.rain_intensity(),
            wind: cur.wind(),
            storm_weight: if cur == Weather::Storm { 1.0 } else { 0.0 },
            current: cur,
            transition_to: None,
            slider_pos: weather_index(cur),
        };
    }

    let u = ((local - fade_start) / (dur - fade_start).max(1.0)).clamp(0.0, 1.0) as f32;
    let s = smoothstep(0.0, 1.0, u);
    let lerp = |a: f32, b: f32, f: f32| a + (b - a) * f;

    // Streets stay wet longer after rain stops, and soak up slightly after rain begins.
    let (rain_f, wet_f) = if next.wetness() < cur.wetness() {
        (smoothstep(0.0, 0.55, u), smoothstep(0.35, 1.0, u))
    } else if next.wetness() > cur.wetness() {
        (smoothstep(0.0, 0.70, u), smoothstep(0.15, 1.0, u))
    } else {
        (s, s)
    };

    let cur_storm = if cur == Weather::Storm { 1.0 } else { 0.0 };
    let next_storm = if next == Weather::Storm { 1.0 } else { 0.0 };

    WeatherSample {
        fog: lerp(cur.fog_amount(), next.fog_amount(), s),
        wetness: lerp(cur.wetness(), next.wetness(), wet_f),
        rain_intensity: lerp(cur.rain_intensity(), next.rain_intensity(), rain_f),
        wind: lerp(cur.wind(), next.wind(), s),
        storm_weight: lerp(cur_storm, next_storm, s),
        current: cur,
        transition_to: Some(next),
        slider_pos: lerp(weather_index(cur), weather_index(next), s),
    }
}

/// User- and debug-configurable atmosphere settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AtmosphereSettings {
    pub mode: VisualMode,
    pub time_of_day: TimeOfDay,
    pub weather: Weather,
    /// Cast real-time building shadows and sun-projected entity shadows.
    pub shadows: bool,
    /// Retain the selected preset even when reflections are throttled.
    pub effects: EffectsQuality,
    /// Baked street-canyon ambient occlusion on city geometry.
    pub canyon_ao: bool,
    /// Dynamic car headlights, taillights, streetlights, traffic lights, sirens & fire glow.
    pub dynamic_lights: bool,
    /// Runtime-computed micro-normals on city tiles for brick/window/wet-road detail.
    pub micro_normals: bool,
    /// Offscreen selective bloom glow on bright headlights, streetlights, sirens & fires.
    pub bloom: bool,
    /// Screen-space reflections on rainy/stormy street puddles.
    pub reflections: bool,
    /// Session seed driving unpredictable `Weather::Dynamic` transitions and lightning.
    pub weather_seed: u64,
    /// Render time `Weather::Dynamic` counts from ([`Self::restart_weather`]).
    pub weather_start: f64,
    /// Optional continuous time-of-day override in 24-hour clock hours (`0.0..=24.0`).
    pub time_override: Option<f32>,
    /// Optional continuous weather override (`0.0 = Clear .. 1.0 = Misty .. 2.0 = Rain .. 3.0 = Storm`).
    pub weather_override: Option<f32>,
}

impl Default for AtmosphereSettings {
    fn default() -> Self {
        Self::classic()
    }
}

impl AtmosphereSettings {
    /// Exact original 1997 look.
    pub fn classic() -> Self {
        Self {
            mode: VisualMode::Classic,
            time_of_day: TimeOfDay::Day,
            weather: Weather::Clear,
            shadows: false,
            effects: EffectsQuality::default(),
            canyon_ao: false,
            dynamic_lights: false,
            micro_normals: false,
            bloom: false,
            reflections: false,
            weather_seed: 0x5EED_CAFE_1997_0001,
            weather_start: 0.0,
            time_override: None,
            weather_override: None,
        }
    }

    /// Enhanced default for interactive play.
    pub fn enhanced() -> Self {
        Self {
            mode: VisualMode::Enhanced,
            time_of_day: TimeOfDay::Cycle,
            weather: Weather::Dynamic,
            shadows: true,
            effects: EffectsQuality::default(),
            canyon_ao: true,
            dynamic_lights: true,
            micro_normals: true,
            bloom: true,
            reflections: true,
            weather_seed: 0x5EED_CAFE_1997_0001,
            weather_start: 0.0,
            time_override: None,
            weather_override: None,
        }
    }

    /// Begin `Weather::Dynamic` afresh at render time `seconds`: a clear spell,
    /// then a sequence unlike the last. The day/night clock runs on.
    pub fn restart_weather(&mut self, seconds: f64) {
        self.weather_seed = splitmix64(&mut self.weather_seed);
        self.weather_start = seconds;
    }

    /// Active weather state `(current, transitioning_to)` at `seconds` for UI display.
    pub fn weather_state(&self, seconds: f64) -> (Weather, Option<Weather>) {
        let sample = evaluate_weather(
            self.weather,
            self.weather_override,
            self.weather_seed,
            seconds - self.weather_start,
        );
        (sample.current, sample.transition_to)
    }

    /// Current continuous weather slider position (`0.0..=3.0`) at `seconds`.
    pub fn weather_slider_value(&self, seconds: f64) -> f32 {
        evaluate_weather(
            self.weather,
            self.weather_override,
            self.weather_seed,
            seconds - self.weather_start,
        )
        .slider_pos
    }

    pub fn post_active(&self) -> bool {
        self.is_enhanced() && self.bloom
    }

    /// Current in-game clock in continuous hours (`0.0..24.0`).
    pub fn clock_hours(&self, seconds: f64) -> f32 {
        if let Some(h) = self.time_override {
            return h.rem_euclid(24.0);
        }
        match self.time_of_day {
            TimeOfDay::Sunrise => 6.5,
            TimeOfDay::Day => 12.0,
            TimeOfDay::GoldenHour => 18.0,
            TimeOfDay::Dusk => 21.0,
            TimeOfDay::Night => 2.0,
            TimeOfDay::Cycle => {
                let phase = ((seconds / DAY_CYCLE_SECONDS) % 1.0) as f32 * 5.0;
                const KNOTS: [f32; 6] = [12.0, 18.0, 21.0, 26.0, 30.5, 36.0];
                let i = (phase.floor() as usize).min(4);
                let t = phase.fract();
                (KNOTS[i] + (KNOTS[i + 1] - KNOTS[i]) * t) % 24.0
            }
        }
    }

    /// Current in-game 24-hour clock `(hour, minute)` and stage label for the
    /// debug overlay, matching the lighting evaluated at `seconds`.
    pub fn clock(&self, seconds: f64) -> (u8, u8, &'static str) {
        let hours = self.clock_hours(seconds);
        let total_mins = (hours * 60.0).floor() as u32 % (24 * 60);
        let h = (total_mins / 60) as u8;
        let m = (total_mins % 60) as u8;
        let stage = match h {
            5..=7 => "Sunrise",
            8..=16 => "Day",
            17..=19 => "Golden Hour",
            20..=21 => "Dusk",
            _ => "Night",
        };
        (h, m, stage)
    }

    pub fn is_enhanced(&self) -> bool {
        self.mode == VisualMode::Enhanced
    }

    pub fn shadows_active(&self) -> bool {
        self.is_enhanced() && self.shadows
    }

    pub fn lights_active(&self) -> bool {
        self.is_enhanced() && self.dynamic_lights
    }

    pub fn reflections_active(&self) -> bool {
        self.is_enhanced() && self.reflections
    }

    /// Sets the toggles an effects level governs.
    pub fn set_quality(&mut self, quality: EffectsQuality) {
        self.effects = quality;
        self.reflections = quality == EffectsQuality::High;
        self.dynamic_lights = quality != EffectsQuality::Low;
    }
}

/// Evaluated lighting parameters for a single frame (in linear RGB).
#[derive(Debug, Clone, Copy)]
pub struct AtmosphereFrame {
    /// Unit vector pointing *toward* the sun/moon in world coords (`x` east, `y` south, `z` up).
    pub sun_dir: Vec3,
    pub sun_color: Vec3,
    pub sun_intensity: f32,
    pub ambient_color: Vec3,
    pub fog_color: Vec3,
    pub fog_density: f32,
    pub height_fog_strength: f32,
    pub shadow_strength: f32,
    pub ao_strength: f32,
    /// How dark/nighttime it is (`0.0` midday .. `1.0` night) for headlight & streetlamp intensity.
    pub night_factor: f32,
    pub wetness: f32,
    pub rain_intensity: f32,
    pub wind: f32,
    pub lightning: f32,
}

fn storm_lightning(seconds: f64, seed: u64) -> f32 {
    // Randomised lightning strikes in 7-second windows so storms don't feel metronomic.
    const SLOT_SECS: f64 = 7.0;
    let t = seconds.max(0.0);
    let slot = (t / SLOT_SECS).floor() as u64;
    let local = (t - slot as f64 * SLOT_SECS) as f32;

    let mut rng = seed ^ slot.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xF1A5_4000_1337;
    if rand_f32(&mut rng) > 0.62 {
        return 0.0;
    }
    let onset = 0.6 + rand_f32(&mut rng) * 5.2;
    let strength = 0.65 + rand_f32(&mut rng) * 0.35;
    let f1 = (1.0 - ((local - onset).abs() / 0.11)).clamp(0.0, 1.0);
    let f2 = if rand_f32(&mut rng) < 0.60 {
        let gap = 0.18 + rand_f32(&mut rng) * 0.16;
        (1.0 - ((local - (onset + gap)).abs() / 0.17)).clamp(0.0, 1.0) * 0.78
    } else {
        0.0
    };
    (f1 * f1).max(f2 * f2) * strength
}

impl AtmosphereFrame {
    /// Evaluate smooth time-of-day lighting at an arbitrary 24-hour clock value (`0.0..=24.0`).
    fn from_hours(hours: f32) -> Self {
        // Knots wrap seamlessly around midnight:
        // 02:00 Night -> 06:30 Sunrise -> 12:00 Day -> 18:00 Golden Hour -> 21:00 Dusk -> 26:00 Night
        let mut h = hours.rem_euclid(24.0);
        if h < 2.0 {
            h += 24.0;
        }
        const KNOTS: [f32; 6] = [2.0, 6.5, 12.0, 18.0, 21.0, 26.0];
        let presets = [
            Self::preset_night(),
            Self::preset_sunrise(),
            Self::preset_day(),
            Self::preset_golden_hour(),
            Self::preset_dusk(),
            Self::preset_night(),
        ];
        for i in 0..5 {
            if h <= KNOTS[i + 1] || i == 4 {
                let t = ((h - KNOTS[i]) / (KNOTS[i + 1] - KNOTS[i])).clamp(0.0, 1.0);
                let s = t * t * (3.0 - 2.0 * t);
                return presets[i].lerp(presets[i + 1], s);
            }
        }
        Self::preset_day()
    }

    /// Evaluate lighting for `settings` at render time `seconds`.
    pub fn evaluate(settings: &AtmosphereSettings, seconds: f64) -> Self {
        let base = if let Some(hours) = settings.time_override {
            Self::from_hours(hours)
        } else {
            match settings.time_of_day {
                TimeOfDay::Sunrise => Self::preset_sunrise(),
                TimeOfDay::Day => Self::preset_day(),
                TimeOfDay::GoldenHour => Self::preset_golden_hour(),
                TimeOfDay::Dusk => Self::preset_dusk(),
                TimeOfDay::Night => Self::preset_night(),
                TimeOfDay::Cycle => {
                    // Full cycle every 10 minutes (120s per stage).
                    let phase = ((seconds / DAY_CYCLE_SECONDS) % 1.0) as f32 * 5.0;
                    let presets = [
                        Self::preset_day(),
                        Self::preset_golden_hour(),
                        Self::preset_dusk(),
                        Self::preset_night(),
                        Self::preset_sunrise(),
                    ];
                    let i = (phase.floor() as usize) % 5;
                    let j = (i + 1) % 5;
                    let t = phase.fract();
                    // Smoothstep blend between presets.
                    let s = t * t * (3.0 - 2.0 * t);
                    presets[i].lerp(presets[j], s)
                }
            }
        };

        let dir = base.sun_dir;

        let wx = evaluate_weather(
            settings.weather,
            settings.weather_override,
            settings.weather_seed,
            seconds - settings.weather_start,
        );
        let wetness = wx.wetness;
        let rain_intensity = wx.rain_intensity;
        let wind = wx.wind;
        let lightning = if wx.storm_weight > 0.01 {
            storm_lightning(seconds, settings.weather_seed) * wx.storm_weight
        } else {
            0.0
        };

        // Overcast rain/storm softens direct sun and cools the ambient slightly.
        let overcast = rain_intensity * 0.45;
        let sun_intensity = base.sun_intensity * (1.0 - overcast);
        let ambient = base.ambient_color * (1.0 - overcast * 0.25)
            + Vec3::new(0.65, 0.78, 1.0) * (lightning * 0.85);
        let shadow_mult = (1.0 - overcast * 0.65) * (1.0 - lightning * 0.6);

        Self {
            sun_dir: dir,
            sun_intensity,
            ambient_color: ambient,
            fog_density: wx.fog,
            height_fog_strength: wx.fog,
            shadow_strength: if settings.shadows {
                base.shadow_strength * shadow_mult
            } else {
                0.0
            },
            ao_strength: if settings.canyon_ao {
                base.ao_strength
            } else {
                0.0
            },
            wetness,
            rain_intensity,
            wind,
            lightning,
            ..base
        }
    }

    fn preset_sunrise() -> Self {
        Self {
            sun_dir: Vec3::new(0.70, -0.36, 0.61).normalize(),
            sun_color: Vec3::new(1.22, 0.86, 0.68),
            sun_intensity: 0.84,
            ambient_color: Vec3::new(0.24, 0.27, 0.40),
            fog_color: Vec3::new(0.54, 0.44, 0.48),
            fog_density: 0.22,
            height_fog_strength: 0.10,
            shadow_strength: 0.76,
            ao_strength: 0.66,
            night_factor: 0.42,
            wetness: 0.0,
            rain_intensity: 0.0,
            wind: 0.0,
            lightning: 0.0,
        }
    }

    fn preset_day() -> Self {
        Self {
            sun_dir: Vec3::new(-0.42, -0.38, 0.82).normalize(),
            sun_color: Vec3::new(1.08, 1.02, 0.94),
            sun_intensity: 0.85,
            ambient_color: Vec3::new(0.32, 0.36, 0.44),
            fog_color: Vec3::new(0.45, 0.56, 0.70),
            fog_density: 0.14,
            height_fog_strength: 0.05,
            shadow_strength: 0.72,
            ao_strength: 0.62,
            night_factor: 0.05,
            wetness: 0.0,
            rain_intensity: 0.0,
            wind: 0.0,
            lightning: 0.0,
        }
    }

    fn preset_golden_hour() -> Self {
        Self {
            sun_dir: Vec3::new(-0.68, -0.44, 0.58).normalize(),
            sun_color: Vec3::new(1.28, 0.80, 0.42),
            sun_intensity: 0.96,
            ambient_color: Vec3::new(0.24, 0.23, 0.36),
            fog_color: Vec3::new(0.56, 0.36, 0.26),
            fog_density: 0.20,
            height_fog_strength: 0.08,
            shadow_strength: 0.80,
            ao_strength: 0.66,
            night_factor: 0.38,
            wetness: 0.0,
            rain_intensity: 0.0,
            wind: 0.0,
            lightning: 0.0,
        }
    }

    fn preset_dusk() -> Self {
        Self {
            sun_dir: Vec3::new(-0.74, -0.35, 0.57).normalize(),
            sun_color: Vec3::new(0.95, 0.44, 0.34),
            sun_intensity: 0.60,
            ambient_color: Vec3::new(0.16, 0.18, 0.32),
            fog_color: Vec3::new(0.18, 0.15, 0.28),
            fog_density: 0.28,
            height_fog_strength: 0.14,
            shadow_strength: 0.68,
            ao_strength: 0.68,
            night_factor: 0.80,
            wetness: 0.0,
            rain_intensity: 0.0,
            wind: 0.0,
            lightning: 0.0,
        }
    }

    fn preset_night() -> Self {
        Self {
            sun_dir: Vec3::new(0.35, -0.45, 0.82).normalize(),
            sun_color: Vec3::new(0.32, 0.42, 0.68),
            sun_intensity: 0.42,
            ambient_color: Vec3::new(0.09, 0.12, 0.22),
            fog_color: Vec3::new(0.05, 0.08, 0.14),
            fog_density: 0.34,
            height_fog_strength: 0.16,
            shadow_strength: 0.55,
            ao_strength: 0.70,
            night_factor: 1.0,
            wetness: 0.0,
            rain_intensity: 0.0,
            wind: 0.0,
            lightning: 0.0,
        }
    }

    fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            sun_dir: self.sun_dir.lerp(other.sun_dir, t).normalize(),
            sun_color: self.sun_color.lerp(other.sun_color, t),
            sun_intensity: self.sun_intensity + (other.sun_intensity - self.sun_intensity) * t,
            ambient_color: self.ambient_color.lerp(other.ambient_color, t),
            fog_color: self.fog_color.lerp(other.fog_color, t),
            fog_density: self.fog_density + (other.fog_density - self.fog_density) * t,
            height_fog_strength: self.height_fog_strength
                + (other.height_fog_strength - self.height_fog_strength) * t,
            shadow_strength: self.shadow_strength
                + (other.shadow_strength - self.shadow_strength) * t,
            ao_strength: self.ao_strength + (other.ao_strength - self.ao_strength) * t,
            night_factor: self.night_factor + (other.night_factor - self.night_factor) * t,
            wetness: self.wetness + (other.wetness - self.wetness) * t,
            rain_intensity: self.rain_intensity + (other.rain_intensity - self.rain_intensity) * t,
            wind: self.wind + (other.wind - self.wind) * t,
            lightning: self.lightning + (other.lightning - self.lightning) * t,
        }
    }

    /// Horizontal ground shadow offset (in render pixels) for an object `height`
    /// pixels above the ground.
    pub fn ground_shadow_offset(&self, height: f32) -> [f32; 2] {
        let z = self.sun_dir.z.max(0.35);
        let scale = height / z;
        // Shadow falls opposite the sun direction.
        [-self.sun_dir.x * scale, -self.sun_dir.y * scale]
    }
}

/// GPU uniform layout shared by `city.wgsl`, `city_shadow.wgsl`, and `sprites.wgsl`
/// at `@group(1) @binding(0)`.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct AtmosphereUniform {
    pub light_view_proj: [[f32; 4]; 4],
    /// `xyz`: unit vector toward sun; `w`: sun intensity.
    pub sun_dir: [f32; 4],
    /// `rgb`: linear sun colour; `w`: shadow strength (0..1).
    pub sun_color: [f32; 4],
    /// `rgb`: linear ambient fill; `w`: canyon AO strength (0..1).
    pub ambient_color: [f32; 4],
    /// `rgb`: linear fog colour; `w`: visible fog bank intensity (0..1).
    pub fog_color: [f32; 4],
    /// `x`: 1.0 when Enhanced, 0.0 when Classic;
    /// `y`: render time in seconds (for drifting fog banks);
    /// `z`: inverse shadow map width;
    /// `w`: depth bias.
    pub params: [f32; 4],
    /// `x`: surface wetness (0..1);
    /// `y`: micro-normal strength (0 or 1);
    /// `z`: active shader light count (0..=24);
    /// `w`: storm lightning flash (0..1).
    pub weather: [f32; 4],
    /// Up to 24 nearby dynamic lights: `xyz` world pos, `w` radius.
    pub lights_pos: [[f32; 4]; MAX_SHADER_LIGHTS],
    /// Up to 24 nearby dynamic lights: `rgb` linear colour * intensity, `w`
    /// where its casters are in `occluders`: the first times 64, plus how many.
    pub lights_col: [[f32; 4]; MAX_SHADER_LIGHTS],
    /// Up to 24 nearby dynamic lights: `xy` dir, `z` cos(half_angle) (<= -1 omni), `w` softness.
    pub lights_dir: [[f32; 4]; MAX_SHADER_LIGHTS],
    /// `x`: casters in `occluders`; `y`: rain intensity; `z`: wide shadow filter.
    pub occluder_info: [f32; 4],
    /// Nearby peds, vehicles & props in each headlight's beam, light by light: `xyz` pos, `w` radius.
    pub occluders: [[f32; 4]; MAX_BEAM_CASTERS],
    /// Which lights reach where: the corner of the grid in map pixels, then
    /// cells to a map pixel.
    pub light_grid_at: [f32; 4],
    /// Row by row, a bit for each light that may reach the cell.
    pub light_grid: [[u32; 4]; LIGHT_GRID * LIGHT_GRID / 4],
}

impl Default for AtmosphereUniform {
    fn default() -> Self {
        Self {
            light_view_proj: Mat4::IDENTITY.to_cols_array_2d(),
            sun_dir: [0.0, 0.0, 1.0, 0.0],
            sun_color: [1.0, 1.0, 1.0, 0.0],
            ambient_color: [1.0, 1.0, 1.0, 0.0],
            fog_color: [0.0, 0.0, 0.0, 0.0],
            params: [0.0, 0.0, 1.0 / SHADOW_MAP_SIZE as f32, 0.0015],
            weather: [0.0; 4],
            lights_pos: [[0.0; 4]; MAX_SHADER_LIGHTS],
            lights_col: [[0.0; 4]; MAX_SHADER_LIGHTS],
            lights_dir: [[0.0, -1.0, -2.0, 0.0]; MAX_SHADER_LIGHTS],
            occluder_info: [0.0; 4],
            occluders: [[0.0; 4]; MAX_BEAM_CASTERS],
            light_grid_at: LightGrid::DARK.at,
            light_grid: LightGrid::DARK.cells,
        }
    }
}

/// Orthographic light-space view-projection matrix centred on the camera's
/// ground focus, snapped to shadow-texel increments to prevent shimmering.
/// Returns `(view_proj, depth_span)` so the fragment shader can keep a
/// constant world-space depth bias.
pub fn sun_view_proj(camera: &Camera, sun_dir: Vec3) -> (Mat4, f32) {
    shadow_projection(camera, sun_dir, SHADOW_MAP_SIZE)
}

fn shadow_projection(camera: &Camera, sun_dir: Vec3, size: u32) -> (Mat4, f32) {
    // Ground focus point under the camera (layer 2 = 128 px).
    let focus = Vec3::new(camera.eye.x, camera.eye.y, 128.0);
    // Generous coverage for 16:9 / 21:9 speed-zoom plus offscreen skyscraper
    // shadow casters so shadows never pop in at the screen edges while driving
    // fast. Quantised in 256-px steps so texel size stays stable during zoom.
    let raw_extent = (camera.eye.z * 1.85 + 360.0).clamp(1152.0, 2304.0);
    let half_extent = (raw_extent / 256.0).ceil() * 256.0;

    // Match `Camera::view`'s coordinate flip `(x, y, z) -> (x, -y, z)`.
    let flip = Mat4::from_scale(Vec3::new(1.0, -1.0, 1.0));
    let dir_rh = Vec3::new(sun_dir.x, -sun_dir.y, sun_dir.z.max(0.25)).normalize();
    let focus_rh = flip.transform_point3(focus);

    // Pull the light well beyond `half_extent` + max building height so tall
    // buildings on the sunward (top-left) side of the screen are never clipped
    // by the near plane when zoomed out at high speed.
    let up = if dir_rh.z.abs() > 0.98 {
        Vec3::Y
    } else {
        Vec3::Z
    };
    let light_dist = half_extent + 1400.0;
    let light_pos_rh = focus_rh + dir_rh * light_dist;
    let raw_view = Mat4::look_at_rh(light_pos_rh, focus_rh, up);

    // Anchor the texel grid to a fixed world point. The camera focus itself
    // always projects to the centre and cannot stabilize camera translation.
    let texel_world = (2.0 * half_extent) / size as f32;
    let origin_ls = raw_view.transform_point3(Vec3::ZERO);
    let snapped_x = (origin_ls.x / texel_world).round() * texel_world;
    let snapped_y = (origin_ls.y / texel_world).round() * texel_world;
    let snap = Mat4::from_translation(Vec3::new(
        snapped_x - origin_ls.x,
        snapped_y - origin_ls.y,
        0.0,
    ));

    let near = 64.0;
    let far = light_dist * 2.0 + 800.0;
    let proj = Mat4::orthographic_rh(
        -half_extent,
        half_extent,
        -half_extent,
        half_extent,
        near,
        far,
    );
    (proj * snap * raw_view * flip, far - near)
}

pub(crate) fn shadow_texture(device: &wgpu::Device, size: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sun shadow map"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: SHADOW_DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

/// GPU resources for atmosphere lighting and the sun shadow map.
pub struct AtmosphereResources {
    pub layout: wgpu::BindGroupLayout,
    pub bind_group: wgpu::BindGroup,
    /// Uniform-only bind group for the depth-only shadow pass (cannot bind the
    /// shadow map texture while rendering into it).
    pub shadow_layout: wgpu::BindGroupLayout,
    pub shadow_bind_group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    device: wgpu::Device,
    shadow_limit: u32,
    shadow_size: u32,
    shadow_view: wgpu::TextureView,
    heightmap: wgpu::Texture,
    pub last_frame: AtmosphereFrame,
    pub last_light_vp: Mat4,
}

impl AtmosphereResources {
    pub fn shadow_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("atmosphere shadow"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        })
    }

    pub fn bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("atmosphere"),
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
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        })
    }

    pub fn new(gpu: &crate::Gpu) -> Self {
        let device = &gpu.device;
        let layout = Self::bind_group_layout(device);
        let shadow_layout = Self::shadow_bind_group_layout(device);
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("atmosphere uniform"),
            size: std::mem::size_of::<AtmosphereUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shadow_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("atmosphere shadow"),
            layout: &shadow_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let heightmap = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("atmosphere heightmap"),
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
        let shadow_size = 1;
        let (shadow_view, bind_group) =
            Self::shadow_resources(device, &layout, &uniform, &heightmap, shadow_size);
        Self {
            layout,
            bind_group,
            shadow_layout,
            shadow_bind_group,
            uniform,
            device: device.clone(),
            shadow_limit: gpu.shadow_limit,
            shadow_size,
            shadow_view,
            heightmap,
            last_frame: AtmosphereFrame::evaluate(&AtmosphereSettings::classic(), 0.0),
            last_light_vp: Mat4::IDENTITY,
        }
    }

    fn shadow_resources(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniform: &wgpu::Buffer,
        heightmap: &wgpu::Texture,
        size: u32,
    ) -> (wgpu::TextureView, wgpu::BindGroup) {
        let shadow_tex = shadow_texture(device, size);
        let shadow_view = shadow_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sun shadow sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let heightmap_view = heightmap.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("atmosphere"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&shadow_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&heightmap_view),
                },
            ],
        });
        (shadow_view, bind_group)
    }

    /// Upload the `256×256` city column heightmap for dynamic light occlusion.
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

    /// Update the atmosphere uniform for this frame. Lights that reach
    /// nothing in `camera`'s view at `aspect` are left out.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        camera: &Camera,
        aspect: f32,
        settings: &AtmosphereSettings,
        seconds: f64,
        shader_lights: &[ShaderLight],
        occluders_in: &[LightOccluder],
    ) -> AtmosphereFrame {
        let frame = AtmosphereFrame::evaluate(settings, seconds);
        // Keep only a placeholder bound when shadows are disabled.
        let size = if settings.shadows_active() {
            settings.effects.shadow_resolution(self.shadow_limit)
        } else {
            1
        };
        if self.shadow_size != size {
            (self.shadow_view, self.bind_group) = Self::shadow_resources(
                &self.device,
                &self.layout,
                &self.uniform,
                &self.heightmap,
                size,
            );
            self.shadow_size = size;
        }
        let (light_vp, depth_span) = shadow_projection(camera, frame.sun_dir, size);
        let shadow_bias = 3.8 / depth_span.max(1.0);
        let data = if settings.is_enhanced() {
            let mut lights_pos = [[0.0; 4]; MAX_SHADER_LIGHTS];
            let mut lights_col = [[0.0; 4]; MAX_SHADER_LIGHTS];
            let mut lights_dir = [[0.0, -1.0, -2.0, 0.0]; MAX_SHADER_LIGHTS];
            let mut occluders = [[0.0; 4]; MAX_BEAM_CASTERS];
            let mut lit = Vec::with_capacity(MAX_SHADER_LIGHTS);
            let mut casters = 0;
            let shader_lights = if settings.dynamic_lights {
                &shader_lights[..shader_lights.len().min(MAX_SHADER_LIGHTS)]
            } else {
                &[]
            };
            let occluders_in = if settings.shadows {
                &occluders_in[..occluders_in.len().min(MAX_OCCLUDERS)]
            } else {
                &[]
            };
            // Sprites and flat faces are lit up to a pixel from where they
            // are drawn.
            const MARGIN: f32 = 2.0;
            let view = Frustum::new(&camera.view_proj(aspect));
            for l in shader_lights {
                if !view.intersects_sphere(Vec3::from(l.pos), l.radius.max(1.0) + MARGIN) {
                    continue;
                }
                let first = casters;
                if l.is_spot() {
                    for o in l
                        .beam_casters(occluders_in)
                        .take(MAX_BEAM_CASTERS - casters)
                    {
                        occluders[casters] = [o.pos[0], o.pos[1], o.pos[2], o.radius];
                        casters += 1;
                    }
                }
                let i = lit.len();
                lit.push(*l);
                lights_pos[i] = [l.pos[0], l.pos[1], l.pos[2], l.radius.max(1.0)];
                lights_col[i] = [
                    l.color[0] * l.intensity,
                    l.color[1] * l.intensity,
                    l.color[2] * l.intensity,
                    (first * 64 + (casters - first)) as f32,
                ];
                lights_dir[i] = l.dir_cone;
            }
            let grid = LightGrid::new(&lit, ground_in_view(camera, aspect));
            AtmosphereUniform {
                light_view_proj: light_vp.to_cols_array_2d(),
                sun_dir: [
                    frame.sun_dir.x,
                    frame.sun_dir.y,
                    frame.sun_dir.z,
                    frame.sun_intensity,
                ],
                sun_color: [
                    frame.sun_color.x,
                    frame.sun_color.y,
                    frame.sun_color.z,
                    frame.shadow_strength,
                ],
                ambient_color: [
                    frame.ambient_color.x,
                    frame.ambient_color.y,
                    frame.ambient_color.z,
                    frame.ao_strength,
                ],
                fog_color: [
                    frame.fog_color.x,
                    frame.fog_color.y,
                    frame.fog_color.z,
                    frame.fog_density,
                ],
                params: [
                    1.0,
                    (seconds % 3600.0) as f32,
                    1.0 / size as f32,
                    shadow_bias,
                ],
                weather: [
                    frame.wetness,
                    if settings.micro_normals { 1.0 } else { 0.0 },
                    lit.len() as f32,
                    frame.lightning,
                ],
                lights_pos,
                lights_col,
                lights_dir,
                occluder_info: [
                    casters as f32,
                    frame.rain_intensity,
                    f32::from(settings.effects == EffectsQuality::High),
                    0.0,
                ],
                occluders,
                light_grid_at: grid.at,
                light_grid: grid.cells,
            }
        } else {
            AtmosphereUniform::default()
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&data));
        self.last_frame = frame;
        self.last_light_vp = light_vp;
        frame
    }

    /// Frustum of the last computed sun shadow camera (for chunk culling).
    pub fn light_frustum(&self) -> Frustum {
        Frustum::new(&self.last_light_vp)
    }

    /// Begin the depth-only shadow pass clearing the shadow map to `1.0`.
    pub fn begin_shadow_pass<'e>(
        &'e self,
        encoder: &'e mut wgpu::CommandEncoder,
    ) -> wgpu::RenderPass<'e> {
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sun shadow"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.shadow_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadow_resolution_tracks_effects_and_device_limit() {
        let mut settings = AtmosphereSettings::enhanced();
        for (quality, size) in [
            (EffectsQuality::Low, 2048),
            (EffectsQuality::Medium, 4096),
            (EffectsQuality::High, 4096),
        ] {
            settings.set_quality(quality);
            assert_eq!(settings.effects.shadow_resolution(8192), size);
            assert_eq!(settings.effects.shadow_resolution(2048), 2048);
        }
    }

    #[test]
    fn camera_translation_keeps_the_world_on_the_same_texel_grid() {
        let sun = AtmosphereFrame::preset_day().sun_dir;
        for size in [2048, 4096] {
            let project = |x| {
                let camera = Camera::top_down(Vec3::new(x, 1200.0, 512.0));
                let (vp, _) = shadow_projection(&camera, sun, size);
                vp.transform_point3(Vec3::new(1500.0, 1100.0, 128.0))
                    .truncate()
                    * (size as f32 * 0.5)
            };
            let shift = project(1500.3) - project(1500.0);
            assert!((shift - shift.round()).length() < 0.002);
        }
    }

    /// How far `headlight_occluder_vis` (`city.wgsl`) lets `light` through
    /// to `dst` past `o`, and whether `dst` is in the beam at all.
    fn shaded(light: &ShaderLight, dst: [f32; 2], o: &LightOccluder) -> bool {
        let (sx, sy) = (dst[0] - light.pos[0], dst[1] - light.pos[1]);
        let len = sx.hypot(sy);
        let [fx, fy, cos_half, soft] = light.dir_cone;
        let in_beam = len > 18.0
            && len < light.radius
            && (sx * fx + sy * fy) / len > cos_half - soft.max(0.08);
        let (ox, oy) = (o.pos[0] - light.pos[0], o.pos[1] - light.pos[1]);
        let proj = (ox * sx + oy * sy) / len;
        let perp = (ox - sx / len * proj).hypot(oy - sy / len * proj);
        let edge = (0.18 + (len - proj) * 0.004).clamp(0.18, 0.55);
        in_beam && proj > 18.0 && proj < len && perp < o.radius * (1.0 + edge)
    }

    #[test]
    fn a_beams_casters_are_all_that_can_shade_it() {
        let mut rng = 7;
        let mut kept = 0;
        for turn in 0..12 {
            let a = turn as f32 * 0.55;
            let light = ShaderLight::spot(
                [1000.0, 2000.0, 144.0],
                195.0,
                [1.0; 3],
                1.0,
                [a.cos(), a.sin()],
                0.72,
                0.16,
            );
            for _ in 0..60 {
                let mut off = || (rand_f32(&mut rng) - 0.5) * 520.0;
                let o = LightOccluder {
                    pos: [1000.0 + off(), 2000.0 + off(), 128.0],
                    radius: 5.0 + off().abs() / 25.0,
                };
                if light.beam_casters(&[o]).next().is_some() {
                    kept += 1;
                    continue;
                }
                for gx in -50..=50 {
                    for gy in -50..=50 {
                        let dst = [1000.5 + gx as f32 * 4.0, 2000.5 + gy as f32 * 4.0];
                        assert!(!shaded(&light, dst, &o), "{o:?} shades {dst:?}");
                    }
                }
            }
        }
        assert!((40..360).contains(&kept), "{kept} of 720 kept");
    }

    /// The lights whose bits are set where `lights_at` (`city.wgsl`) looks.
    fn grid_at(grid: &LightGrid, at: Vec2) -> u32 {
        let c = (at - Vec2::new(grid.at[0], grid.at[1])) * Vec2::new(grid.at[2], grid.at[3]);
        if c.min_element() < 0.0 || c.max_element() >= LIGHT_GRID as f32 {
            return 0;
        }
        let i = c.y as usize * LIGHT_GRID + c.x as usize;
        grid.cells[i / 4][i % 4]
    }

    #[test]
    fn the_light_grid_has_every_light_that_reaches_a_pixel() {
        let mut rng = 11;
        let mut off = |size: f32| (rand_f32(&mut rng) - 0.5) * size;
        let lights: Vec<ShaderLight> = (0..MAX_SHADER_LIGHTS)
            .map(|i| {
                let pos = [1000.0 + off(1400.0), 2000.0 + off(900.0), 150.0];
                let r = 150.0 + off(120.0);
                if i % 2 == 0 {
                    return ShaderLight::point(pos, r, [1.0; 3], 1.0);
                }
                let a = off(6.3);
                ShaderLight::spot(pos, r, [1.0; 3], 1.0, [a.cos(), a.sin()], 0.72, 0.16)
            })
            .collect();
        // Straight down, tilted, and over the horizon, where all of the
        // ground the lights reach is kept.
        for pitch in [0.0, 0.5, 1.4] {
            let mut camera = Camera::top_down(Vec3::new(1000.0, 2000.0, 640.0));
            camera.pitch = pitch;
            let view = ground_in_view(&camera, 1.6);
            assert_eq!(view.is_none(), pitch > 1.0);
            let grid = LightGrid::new(&lights, view);
            let vp = camera.view_proj(1.6);
            let (mut seen, mut set, mut lit) = (0, 0, 0);
            for gx in -150..=150 {
                for gy in -100..=100 {
                    let at = Vec2::new(1000.3 + gx as f32 * 8.0, 2000.3 + gy as f32 * 8.0);
                    // Both on the ground and up a wall.
                    if ![0.0, 128.0, 384.0].iter().any(|&z| {
                        let c = vp * at.extend(z).extend(1.0);
                        c.w > 0.0 && c.x.abs() <= c.w && c.y.abs() <= c.w
                    }) {
                        continue;
                    }
                    seen += 1;
                    let bits = grid_at(&grid, at);
                    set += bits.count_ones();
                    for (i, l) in lights.iter().enumerate() {
                        let to = at - Vec2::new(l.pos[0], l.pos[1]);
                        let d = to.length();
                        let [fx, fy, cos_half, soft] = l.dir_cone;
                        let in_beam =
                            !l.is_spot() || (to.x * fx + to.y * fy) / d > cos_half - soft.max(0.08);
                        if d < l.radius && in_beam {
                            lit += 1;
                            assert!(bits & (1 << i) != 0, "light {i} misses {at}");
                        }
                    }
                }
            }
            assert!(seen > 1000);
            // And few that do not.
            assert!(set < lit * 2, "{set} set, {lit} lit");
        }
        assert_eq!(LightGrid::new(&[], None), LightGrid::DARK);
    }

    #[test]
    fn the_uniform_fits_webgl2() {
        let limit = wgpu::Limits::downlevel_webgl2_defaults().max_uniform_buffer_binding_size;
        assert!(std::mem::size_of::<AtmosphereUniform>() as u64 <= limit);
    }

    #[test]
    fn dynamic_weather_visits_multiple_states_and_varies_by_seed() {
        let mut a = AtmosphereSettings::enhanced();
        a.weather = Weather::Dynamic;
        a.weather_seed = 0x1234_5678_9ABC_DEF0;

        let mut b = a;
        b.weather_seed = 0xFEDC_BA98_7654_3210;

        let mut seen = [false; 4];
        let mut diffs = 0usize;
        // Forty hours: storms are rare.
        for step in 0..2400 {
            let t = f64::from(step) * 60.0;
            let fa = AtmosphereFrame::evaluate(&a, t);
            let fb = AtmosphereFrame::evaluate(&b, t);
            let (cur, _) = a.weather_state(t);
            match cur {
                Weather::Clear => seen[0] = true,
                Weather::Misty => seen[1] = true,
                Weather::Rain => seen[2] = true,
                Weather::Storm => seen[3] = true,
                Weather::Dynamic => panic!("resolved weather must be a concrete preset"),
            }
            if (fa.rain_intensity - fb.rain_intensity).abs() > 0.05
                || (fa.fog_density - fb.fog_density).abs() > 0.05
            {
                diffs += 1;
            }
        }
        assert!(
            seen.iter().all(|&s| s),
            "expected all 4 weather states to occur: {seen:?}"
        );
        assert!(
            diffs > 240,
            "expected different seeds to produce distinct timelines"
        );
    }

    #[test]
    fn dynamic_weather_starts_clear_then_keeps_you_guessing() {
        const SEEDS: u64 = 1000;
        let mut first_change = Vec::new();
        let (mut bad, mut total) = (0, 0);
        for seed in 0..SEEDS {
            let mut a = AtmosphereSettings::enhanced();
            a.weather_seed = seed;
            // A level loaded an hour into the session starts clear as well.
            a.restart_weather(3600.0);
            let mut changed = None;
            for step in 0..=240 {
                let t = f64::from(step) * 15.0;
                let clear = a.weather_state(3600.0 + t) == (Weather::Clear, None);
                assert!(clear || t > 240.0, "seed {seed} changed after {t} s");
                if !clear {
                    changed.get_or_insert(t);
                }
                total += 1;
                bad += usize::from(!clear);
            }
            first_change.push(changed.unwrap_or(f64::INFINITY));
        }
        // Clear most of the first hour.
        assert!(bad * 5 < total * 2, "{bad} of {total} samples not clear");
        // The first change comes anywhere over a wide stretch.
        first_change.sort_by(f64::total_cmp);
        let at = |pc: usize| first_change[first_change.len() * pc / 100];
        assert!(at(10) < 400.0 && at(90) > 900.0, "{} {}", at(10), at(90));
    }

    #[test]
    fn mist_is_no_sign_of_rain() {
        let mut rng = 7;
        let mut follows = |from: Weather, to: Weather| {
            (0..10_000)
                .filter(|_| pick_next_weather(from, &mut rng) == to)
                .count()
        };
        assert!(follows(Weather::Misty, Weather::Clear) > 9_000);
        assert!(follows(Weather::Misty, Weather::Rain) < 1_000);
        assert!(follows(Weather::Rain, Weather::Misty) < 1_000);
        assert!(follows(Weather::Clear, Weather::Rain) > 4_000);
        // Nothing follows itself.
        for w in [
            Weather::Clear,
            Weather::Misty,
            Weather::Rain,
            Weather::Storm,
        ] {
            assert_eq!(follows(w, w), 0, "{w:?}");
        }
    }

    #[test]
    fn restarting_the_weather_changes_the_sequence() {
        let mut a = AtmosphereSettings::enhanced();
        let seed = a.weather_seed;
        a.restart_weather(10.0);
        assert_ne!(a.weather_seed, seed);
        assert_eq!(a.weather_state(10.0), (Weather::Clear, None));
    }

    #[test]
    fn effects_quality_sets_reflections_and_lights() {
        let mut s = AtmosphereSettings::enhanced();
        s.set_quality(EffectsQuality::Medium);
        assert!(!s.reflections_active() && s.lights_active() && s.shadows_active());
        s.set_quality(EffectsQuality::Low);
        assert!(!s.reflections_active() && !s.lights_active() && s.shadows_active());
        s.set_quality(EffectsQuality::High);
        assert!(s.reflections_active() && s.lights_active());
        for q in EffectsQuality::ALL {
            assert_eq!(EffectsQuality::from_index(q.index()), Some(q));
        }
        assert_eq!(EffectsQuality::from_index(3), None);
    }

    #[test]
    fn reflections_active_respects_mode_and_toggle() {
        let classic = AtmosphereSettings::classic();
        assert!(!classic.reflections);
        assert!(!classic.reflections_active());

        let mut enhanced = AtmosphereSettings::enhanced();
        assert!(enhanced.reflections);
        assert!(enhanced.reflections_active());

        enhanced.reflections = false;
        assert!(!enhanced.reflections_active());

        enhanced.reflections = true;
        enhanced.mode = VisualMode::Classic;
        assert!(!enhanced.reflections_active());
    }
}
