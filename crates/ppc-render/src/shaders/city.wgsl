// The city mesh, palette-indexed, with optional directional sun, real-time
// shadow map, baked street-canyon AO, and height/distance fog.
//
// Ported from Carnage3D gamedata/shaders/city_mesh.glsl (MIT, (c) 2019
// jericho): tiles stay 8-bit and are coloured here, so remaps and animation
// are table lookups. Every read is a textureLoad, which WebGL2 runs as
// texelFetch, and no texture is filtered.

struct Globals {
    view_proj: mat4x4<f32>,
    // xyz: eye in map pixels.
    camera: vec4<f32>,
    // x: debug view (0 normal, 1 faces by kind, 2 flat blocks).
    params: vec4<u32>,
};

struct Atmosphere {
    light_view_proj: mat4x4<f32>,
    // xyz: unit vector toward sun; w: sun intensity.
    sun_dir: vec4<f32>,
    // rgb: linear sun colour; w: shadow strength.
    sun_color: vec4<f32>,
    // rgb: linear ambient fill; w: canyon AO strength.
    ambient_color: vec4<f32>,
    // rgb: linear fog colour; w: visible fog bank intensity.
    fog_color: vec4<f32>,
    // x: 1.0 Enhanced / 0.0 Classic; y: render time secs; z: shadow texel; w: shadow bias.
    params: vec4<f32>,
    // x: wetness; y: micro-normals enabled; z: active shader light count; w: lightning.
    weather: vec4<f32>,
    // Up to 24 nearby dynamic lights: xyz world pos, w radius.
    lights_pos: array<vec4<f32>, 24>,
    // Up to 24 nearby dynamic lights: rgb linear colour * intensity,
    // w where its casters are in occluders (the first * 64 + how many).
    lights_col: array<vec4<f32>, 24>,
    // Up to 24 nearby dynamic lights: xy dir, z cos(half_angle) (<= -1 omni), w softness.
    lights_dir: array<vec4<f32>, 24>,
    // x: casters in occluders; y: rain intensity.
    occluder_info: vec4<f32>,
    // Peds, vehicles & street props in each headlight's beam, light by light.
    occluders: array<vec4<f32>, 192>,
    // Which lights reach where: xy the grid's corner in map pixels, zw cells
    // to a map pixel.
    light_grid_at: vec4<f32>,
    // Row by row, a bit for each light that may reach the cell.
    light_grid: array<vec4<u32>, 256>,
};

@group(0) @binding(0) var<uniform> g: Globals;
// 8-bit tiles, 32 across.
@group(0) @binding(1) var atlas: texture_2d<u32>;
// RGBA palettes, 8 per row.
@group(0) @binding(2) var palettes: texture_2d<f32>;
// Per tile: the tile it shows now (animation).
@group(0) @binding(3) var anim: texture_2d<u32>;
// Per tile: its palette under lid remaps 0..3.
@group(0) @binding(4) var tile_palettes: texture_2d<u32>;

@group(1) @binding(0) var<uniform> atmo: Atmosphere;
@group(1) @binding(1) var shadow_map: texture_depth_2d;
@group(1) @binding(2) var shadow_sampler: sampler_comparison;
@group(1) @binding(3) var heightmap: texture_2d<u32>;

const TABLE_WIDTH: u32 = 256u;
const TILES_PER_ROW: u32 = 32u;
const PALETTES_PER_ROW: u32 = 8u;

const LIGHT_GRID: u32 = 32u;

const FLAT: u32 = 2u;
const PUDDLE: u32 = 4u;
const SSR_MAX_DEPTH: f32 = 6144.0;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    // Texel coordinates within the tile, 0..64.
    @location(0) uv: vec2<f32>,
    // Atlas origin of the tile shown.
    @location(1) @interpolate(flat) origin: vec2<u32>,
    // x: palette; y: flags.
    @location(2) @interpolate(flat) palette_flags: vec2<u32>,
    // World position in map pixels.
    @location(3) world_pos: vec3<f32>,
    // Baked vertex ambient occlusion (0..1, 1 = unoccluded).
    @location(4) ao: f32,
    // Linear view depth (clip.w) for SSR depth encoding.
    @location(5) view_depth: f32,
};

fn table_at(i: u32) -> vec2<i32> {
    return vec2<i32>(i32(i % TABLE_WIDTH), i32(i / TABLE_WIDTH));
}

@vertex
fn vs_main(@location(0) pos: vec4<u32>, @location(1) attr: vec4<u32>) -> VsOut {
    var world = vec3<f32>(pos.xyz);
    let flags = attr.w;
    if ((flags & FLAT) != 0u) {
        // A flat block shares its plane with a neighbour's wall; half a
        // pixel towards the eye decides which one shows.
        world += normalize(g.camera.xyz - world) * 0.5;
    }
    let tile = textureLoad(anim, table_at(pos.w), 0).r;
    let pals = textureLoad(tile_palettes, table_at(tile), 0);
    let remap = min(attr.z & 3u, 3u);
    let occ = f32(attr.z >> 2u) / 63.0;
    var out: VsOut;
    out.clip = g.view_proj * vec4<f32>(world, 1.0);
    out.uv = vec2<f32>(attr.xy);
    out.origin = vec2<u32>((tile % TILES_PER_ROW) * 64u, (tile / TILES_PER_ROW) * 64u);
    out.palette_flags = vec2<u32>(pals[remap], flags);
    out.world_pos = world;
    out.ao = 1.0 - occ;
    out.view_depth = out.clip.w;
    return out;
}

fn debug_colour(flags: u32) -> vec3<f32> {
    let face = (flags >> 4u) & 7u;
    switch face {
        case 0u: { return vec3<f32>(0.9, 0.3, 0.3); }   // west
        case 1u: { return vec3<f32>(0.3, 0.9, 0.3); }   // east
        case 2u: { return vec3<f32>(0.3, 0.3, 0.9); }   // north
        case 3u: { return vec3<f32>(0.9, 0.9, 0.3); }   // south
        default: { return vec3<f32>(0.6, 0.6, 0.6); }   // lid
    }
}

fn face_normal(flags: u32) -> vec3<f32> {
    let face = (flags >> 4u) & 7u;
    switch face {
        case 0u: { return vec3<f32>(-1.0, 0.0, 0.0); }  // west
        case 1u: { return vec3<f32>(1.0, 0.0, 0.0); }   // east
        case 2u: { return vec3<f32>(0.0, -1.0, 0.0); }  // north
        case 3u: { return vec3<f32>(0.0, 1.0, 0.0); }   // south
        default: { return vec3<f32>(0.0, 0.0, 1.0); }   // lid
    }
}

fn sample_shadow(world_pos: vec3<f32>, normal: vec3<f32>) -> f32 {
    if (atmo.sun_color.w <= 0.001) {
        return 1.0;
    }
    let biased_pos = world_pos + normal * 1.6;
    let light_clip = atmo.light_view_proj * vec4<f32>(biased_pos, 1.0);
    let ndc = light_clip.xyz / light_clip.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let depth = ndc.z - atmo.params.w;
    if (uv.x <= 0.0 || uv.x >= 1.0 || uv.y <= 0.0 || uv.y >= 1.0 || depth <= 0.0 || depth >= 1.0) {
        return 1.0;
    }
    let texel = atmo.params.z * 0.85;
    var vis = 0.0;
    vis += textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>(-texel, -texel), depth);
    vis += textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>( texel, -texel), depth);
    vis += textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>(-texel,  texel), depth);
    vis += textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>( texel,  texel), depth);
    // Soft border fade so shadows never hard-pop even in extreme fly-camera views.
    let edge = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
    let fade = smoothstep(0.0, 0.06, edge);
    return mix(1.0, vis * 0.25, atmo.sun_color.w * fade);
}

fn hash2(p: vec2<i32>) -> f32 {
    var h = bitcast<u32>(p.x) * 374761393u + bitcast<u32>(p.y) * 668265263u;
    h = (h ^ (h >> 13u)) * 1274126177u;
    h = h ^ (h >> 16u);
    return f32(h >> 8u) * (1.0 / 16777216.0);
}

/// Animated concentric raindrop ripples in world XY.
/// Returns `xy` normal slope perturbation and `z` subtle ring glint.
fn rain_ripples(world_xy: vec2<f32>, time: f32, cell_size: f32, seed_off: vec2<f32>) -> vec3<f32> {
    let p = world_xy / cell_size + seed_off;
    let cell_f = floor(p);
    let f = p - cell_f;
    let cell = vec2<i32>(cell_f);
    let h1 = hash2(cell);
    let h2 = hash2(cell + vec2<i32>(19, 47));
    let h3 = hash2(cell + vec2<i32>(73, 11));
    // Keep drop centers away from cell borders so rings don't clip abruptly.
    let center = vec2<f32>(0.24 + h1 * 0.52, 0.24 + h2 * 0.52);
    let age = fract(time * 1.15 + h3);
    let delta = f - center;
    let dist = length(delta);
    let radius = age * 0.44;
    let diff = dist - radius;
    let ring = exp(-(diff * diff) / 0.0018);
    let fade = smoothstep(0.0, 0.08, age) * (1.0 - age) * (1.0 - age);
    let slope = -diff * ring * fade * 26.0;
    let dir = delta / max(dist, 0.001);
    return vec3<f32>(dir * slope, ring * fade);
}

fn value_noise(p: vec2<f32>) -> f32 {
    let i_f = floor(p);
    let f = p - i_f;
    let i = vec2<i32>(i_f);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash2(i);
    let b = hash2(i + vec2<i32>(1, 0));
    let c = hash2(i + vec2<i32>(0, 1));
    let d = hash2(i + vec2<i32>(1, 1));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn drifting_fog(world_pos: vec3<f32>, shadow: f32) -> vec2<f32> {
    let amount = atmo.fog_color.w;
    if (amount <= 0.001) {
        return vec2<f32>(0.0, 0.0);
    }
    let t = atmo.params.y;
    let p1 = world_pos.xy * 0.0038 + vec2<f32>(t * 0.14, t * 0.07);
    let p2 = world_pos.xy * 0.0092 + vec2<f32>(-t * 0.11, t * 0.16);
    let n = value_noise(p1) * 0.65 + value_noise(p2) * 0.35;
    // Distinct billowy banks with clear gaps between them.
    let bank = smoothstep(0.30, 0.78, n);
    // Hugs streets and parks; thins out on tall rooftops so skyscrapers rise above the mist.
    let height_mask = clamp((240.0 - world_pos.z) / 140.0, 0.08, 1.0);
    let alpha = clamp(bank * height_mask * amount * 0.68, 0.0, 0.72);
    return vec2<f32>(alpha, mix(0.65, 1.15, shadow));
}

fn tonemap_aces(x: vec3<f32>) -> vec3<f32> {
    let a = vec3<f32>(2.51);
    let b = vec3<f32>(0.03);
    let c = vec3<f32>(2.43);
    let d = vec3<f32>(0.59);
    let e = vec3<f32>(0.14);
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn sample_tile_luma(origin: vec2<u32>, t: vec2<u32>, pal: u32) -> f32 {
    let idx = textureLoad(atlas, vec2<i32>(origin + t), 0).r;
    let at = vec2<i32>(i32((pal % PALETTES_PER_ROW) * 256u + idx), i32(pal / PALETTES_PER_ROW));
    let c = textureLoad(palettes, at, 0).rgb;
    return dot(c, vec3<f32>(0.299, 0.587, 0.114));
}

fn perturbed_normal(flags: u32, origin: vec2<u32>, t: vec2<u32>, pal: u32) -> vec3<f32> {
    let base_n = face_normal(flags);
    if (atmo.weather.y < 0.5 || (flags & FLAT) != 0u) {
        return base_n;
    }
    let face = (flags >> 4u) & 7u;
    let is_lid = face >= 4u;
    let t_l = select(vec2<u32>(select(0u, t.x - 1u, t.x > 0u), t.y), vec2<u32>((t.x + 63u) & 63u, t.y), is_lid);
    let t_r = select(vec2<u32>(min(t.x + 1u, 63u), t.y), vec2<u32>((t.x + 1u) & 63u, t.y), is_lid);
    let t_u = select(vec2<u32>(t.x, select(0u, t.y - 1u, t.y > 0u)), vec2<u32>(t.x, (t.y + 63u) & 63u), is_lid);
    let t_d = select(vec2<u32>(t.x, min(t.y + 1u, 63u)), vec2<u32>(t.x, (t.y + 1u) & 63u), is_lid);

    // Soft-clamp gradients so painted road lines don't emboss harshly.
    let gx = clamp(sample_tile_luma(origin, t_r, pal) - sample_tile_luma(origin, t_l, pal), -0.45, 0.45);
    let gy = clamp(sample_tile_luma(origin, t_d, pal) - sample_tile_luma(origin, t_u, pal), -0.45, 0.45);
    let strength = select(0.42, 0.22, is_lid);

    var tangent = vec3<f32>(1.0, 0.0, 0.0);
    var bitangent = vec3<f32>(0.0, 1.0, 0.0);
    switch face {
        case 0u: { tangent = vec3<f32>(0.0, 1.0, 0.0); bitangent = vec3<f32>(0.0, 0.0, -1.0); }
        case 1u: { tangent = vec3<f32>(0.0, -1.0, 0.0); bitangent = vec3<f32>(0.0, 0.0, -1.0); }
        case 2u: { tangent = vec3<f32>(-1.0, 0.0, 0.0); bitangent = vec3<f32>(0.0, 0.0, -1.0); }
        case 3u: { tangent = vec3<f32>(1.0, 0.0, 0.0); bitangent = vec3<f32>(0.0, 0.0, -1.0); }
        default: { tangent = vec3<f32>(1.0, 0.0, 0.0); bitangent = vec3<f32>(0.0, 1.0, 0.0); }
    }
    return normalize(base_n - tangent * (gx * strength) - bitangent * (gy * strength));
}

// The lights that may reach a pixel, a bit for each (`LightGrid` in
// atmosphere.rs).
fn lights_at(world_xy: vec2<f32>) -> u32 {
    let c = (world_xy - atmo.light_grid_at.xy) * atmo.light_grid_at.zw;
    if (min(c.x, c.y) < 0.0 || max(c.x, c.y) >= f32(LIGHT_GRID)) {
        return 0u;
    }
    let i = u32(c.y) * LIGHT_GRID + u32(c.x);
    return atmo.light_grid[i / 4u][i % 4u];
}

fn light_visibility(origin: vec3<f32>, dst: vec3<f32>) -> f32 {
    let ray_z = max(origin.z, dst.z) + 12.0;
    var vis = 1.0;
    // Stop at t = 0.80 so a light illuminating a building's front facade never
    // self-occludes on that building's own column.
    for (var i = 1u; i <= 6u; i += 1u) {
        let t = 0.12 + f32(i) * 0.115;
        let s = mix(origin.xy, dst.xy, t);
        let cell = vec2<i32>(clamp(floor(s / 64.0), vec2<f32>(0.0), vec2<f32>(255.0)));
        let col_h = f32(textureLoad(heightmap, cell, 0).r) * 64.0;
        if (col_h > ray_z) {
            vis *= 0.25;
            if (vis < 0.05) {
                return 0.0;
            }
        }
    }
    return vis;
}

// How much of a headlight at `origin` gets past the things in its beam,
// which `casters` locates (lights_col.w). The CPU lists them by the limits
// here (`beam_casters` in atmosphere.rs): keep the two in step.
fn headlight_occluder_vis(origin: vec3<f32>, dst: vec3<f32>, casters: f32) -> f32 {
    let packed_range = u32(casters + 0.5);
    let first = packed_range / 64u;
    let count = packed_range % 64u;
    if (count == 0u) {
        return 1.0;
    }
    let seg = dst.xy - origin.xy;
    let seg_len = length(seg);
    if (seg_len <= 18.0) {
        return 1.0;
    }
    let seg_dir = seg / seg_len;
    var vis = 1.0;
    for (var j = 0u; j < 48u; j += 1u) {
        if (j >= count) {
            break;
        }
        let o = atmo.occluders[first + j];
        if (abs(o.z - dst.z) > 42.0) {
            continue;
        }
        let to_occ = o.xy - origin.xy;
        let proj = dot(to_occ, seg_dir);
        if (proj <= 18.0 || proj >= seg_len) {
            continue;
        }
        let perp = length(to_occ - seg_dir * proj);
        let r = o.w;
        let soft = clamp(0.18 + (seg_len - proj) * 0.004, 0.18, 0.55);
        if (perp < r * (1.0 + soft)) {
            let shadow_t = smoothstep(r * (1.0 - soft), r * (1.0 + soft), perp);
            // Keep a faint bounce fill so shadows feel natural rather than pure black.
            vis *= mix(0.12, 1.0, shadow_t);
            if (vis <= 0.13) {
                return vis;
            }
        }
    }
    return vis;
}

struct AtmoResult {
    srgb: vec3<f32>,
    puddle: f32,
    fog_alpha: f32,
};

fn encode_depth16(linear_depth: f32) -> vec2<f32> {
    let q = round(clamp(linear_depth / SSR_MAX_DEPTH, 0.0, 1.0) * 65535.0);
    let hi = floor(q / 256.0);
    let lo = q - hi * 256.0;
    return vec2<f32>(hi / 255.0, lo / 255.0);
}

fn apply_atmosphere_ex(
    srgb: vec3<f32>,
    world_pos: vec3<f32>,
    flags: u32,
    ao: f32,
    origin: vec2<u32>,
    t: vec2<u32>,
    pal: u32,
) -> AtmoResult {
    var albedo = pow(max(srgb, vec3<f32>(0.0)), vec3<f32>(2.2));
    let base_n = face_normal(flags);
    let normal = perturbed_normal(flags, origin, t, pal);
    let is_flat = (flags & FLAT) != 0u;
    let is_lid = base_n.z > 0.5;

    // Wet asphalt & procedural puddle mask on paved street lids (never grass, trees, or roofs).
    let wetness = atmo.weather.x;
    let rain_intensity = atmo.occluder_info.y;
    let time = atmo.params.y;
    let can_puddle = (flags & PUDDLE) != 0u;
    // Also guard against green verge/foliage pixels painted onto pavement blocks.
    let green_excess = srgb.g - max(srgb.r, srgb.b);
    let non_grass = 1.0 - smoothstep(0.025, 0.075, green_excess);
    var puddle = 0.0;
    var ripple = vec3<f32>(0.0);
    if (wetness > 0.01 && is_lid && !is_flat) {
        if (can_puddle && non_grass > 0.01) {
            let pn = value_noise(world_pos.xy * 0.013) * 0.62
                + value_noise(world_pos.xy * 0.031 + vec2<f32>(17.3, 9.1)) * 0.38;
            // No puddles in Clear or Misty (wetness <= 0.12); pools form as rain begins.
            let puddle_gate = smoothstep(0.14, 0.42, wetness);
            let thresh = mix(0.75, 0.52, wetness);
            puddle = smoothstep(thresh, thresh + 0.08, pn) * puddle_gate * non_grass;
            let wet_rim = smoothstep(thresh - 0.08, thresh + 0.02, pn) * puddle_gate * non_grass;
            // Damp surfaces and puddle rims look deeper/richer.
            albedo *= mix(1.0, 0.78, wetness * 0.24 + wet_rim * 0.20);
            if (puddle > 0.02 && rain_intensity > 0.01) {
                let r1 = rain_ripples(world_pos.xy, time, 28.0, vec2<f32>(0.0, 0.0));
                let r2 = rain_ripples(world_pos.xy, time * 1.18, 44.0, vec2<f32>(11.4, 29.2));
                ripple = (r1 + r2 * 0.8) * (puddle * rain_intensity);
            }
        } else {
            // Non-paved horizontal surfaces still darken slightly when wet, without pooling.
            albedo *= mix(1.0, 0.86, wetness * 0.25);
        }
    }
    // Puddles flatten asphalt micro-normals into smoother pools perturbed by rain ripples.
    let n = normalize(mix(normal, base_n, puddle * 0.85) + vec3<f32>(ripple.xy * 0.18, 0.0));
    let view_dir = normalize(g.camera.xyz - world_pos);

    var ndotl = max(dot(n, atmo.sun_dir.xyz), 0.0);
    if (is_flat) {
        ndotl = abs(dot(base_n, atmo.sun_dir.xyz)) * 0.65 + 0.35;
    }
    let shadow = sample_shadow(world_pos, base_n);
    let ao_factor = mix(1.0, ao, atmo.ambient_color.w);
    let hemi = select(0.90, 1.06, is_lid);
    var diffuse = atmo.ambient_color.rgb * hemi * ao_factor
        + atmo.sun_color.rgb * (atmo.sun_dir.w * ndotl * shadow);
    var spec = vec3<f32>(0.0);

    // Sun/moon sheen on wet roads and puddles.
    if (wetness > 0.01 && can_puddle && non_grass > 0.01) {
        let h_sun = normalize(atmo.sun_dir.xyz + view_dir);
        let shininess = mix(14.0, 32.0, puddle);
        let s_sun = pow(max(dot(n, h_sun), 0.0), shininess) * shadow * atmo.sun_dir.w;
        spec += atmo.sun_color.rgb * s_sun * mix(0.10, 0.42, puddle) * wetness * non_grass;
    }

    // Dynamic shader lights (true albedo * light illumination + wet-road specular).
    var reach = lights_at(world_pos.xy);
    for (var tried = 0u; tried < 24u; tried += 1u) {
        if (reach == 0u) {
            break;
        }
        // The lowest bit set, and its number from the exponent of it as a
        // float: WebGL2 has no firstTrailingBit.
        let bit = reach & (~reach + 1u);
        reach ^= bit;
        let i = (bitcast<u32>(f32(bit)) >> 23u) - 127u;
        let lp = atmo.lights_pos[i];
        let to_l = lp.xyz - world_pos;
        let d2 = dot(to_l, to_l);
        let r2 = lp.w * lp.w;
        if (d2 >= r2) {
            continue;
        }
        let d = sqrt(d2);
        var cone_mask = 1.0;
        let lcone = atmo.lights_dir[i];
        if (lcone.z > -0.99) {
            let from_l = world_pos.xy - lp.xy;
            let fwd_proj = dot(from_l, lcone.xy);
            if (fwd_proj <= 0.0) {
                continue;
            }
            let d_xy = length(from_l);
            let align = fwd_proj / max(d_xy, 0.0001);
            let soft = max(lcone.w, 0.08);
            cone_mask = smoothstep(lcone.z - soft, lcone.z + soft, align);
            if (cone_mask <= 0.002) {
                continue;
            }
        }
        let ldir = to_l / max(d, 0.001);
        // Spotlights (car headlights) sit low above the asphalt; keep horizontal
        // road illumination strong even at shallow grazing angles.
        let base_ndotl = max(dot(n, ldir), 0.0);
        let spot_floor = select(0.0, 0.65, lcone.z > -0.99 && is_lid);
        let l_ndotl = select(max(base_ndotl, spot_floor), 0.55, is_flat);
        let shiny = wetness > 0.01 && can_puddle && non_grass > 0.01;
        // Facing away, with no sheen to catch it either: whatever is in the
        // light's way, it adds nothing.
        if (l_ndotl <= 0.0 && !shiny) {
            continue;
        }
        var lvis = light_visibility(lp.xyz, world_pos);
        if (lvis <= 0.005) {
            continue;
        }
        if (lcone.z > -0.99) {
            lvis *= headlight_occluder_vis(lp.xyz, world_pos, atmo.lights_col[i].w);
        }
        let att = 1.0 - d / lp.w;
        let falloff = att * att * lvis * cone_mask;
        let lc = atmo.lights_col[i].rgb;
        diffuse += lc * (falloff * l_ndotl);

        if (shiny) {
            let h = normalize(ldir + view_dir);
            let shininess = mix(12.0, 28.0, puddle);
            let s = pow(max(dot(n, h), 0.0), shininess);
            spec += lc * (falloff * s * mix(0.16, 0.85, puddle) * wetness * non_grass);
        }
    }

    var lit = albedo * diffuse + spec;

    // Subtle mirror-like sky reflection & raindrop ripple glints inside puddles.
    if (puddle > 0.01) {
        let sky_drift = value_noise(world_pos.xy * 0.009 + vec2<f32>(time * 0.08, -time * 0.04) + ripple.xy * 1.2);
        let sky_base = atmo.fog_color.rgb * (0.78 + 0.36 * sky_drift)
            + atmo.ambient_color.rgb * 0.30
            + atmo.sun_color.rgb * (atmo.sun_dir.w * 0.14 * shadow)
            + vec3<f32>(0.70, 0.84, 1.0) * (atmo.weather.w * 0.45);
        let sky_refl = sky_base * mix(0.45, 1.0, ao_factor) * mix(0.65, 1.0, shadow);
        let ndotv = max(dot(n, view_dir), 0.0);
        let fresnel = 0.20 + 0.16 * pow(1.0 - ndotv, 2.2);
        lit = mix(lit, sky_refl, puddle * fresnel);
        // Subtle glint on expanding raindrop rings.
        lit += (sky_base + vec3<f32>(0.18, 0.22, 0.28)) * (ripple.z * 0.14);
    }

    let fog = drifting_fog(world_pos, shadow);
    if (fog.x > 0.001) {
        lit = mix(lit, atmo.fog_color.rgb * fog.y, fog.x);
    }

    let mapped = tonemap_aces(lit);
    var res: AtmoResult;
    res.srgb = pow(mapped, vec3<f32>(1.0 / 2.2));
    res.puddle = puddle;
    res.fog_alpha = fog.x;
    return res;
}

struct FsSsrOut {
    @location(0) color: vec4<f32>,
    @location(1) gbuf: vec4<f32>,
};

// The colour index under a fragment, in the tile it shows.
fn tile_index(in: VsOut, t: vec2<u32>) -> u32 {
    return textureLoad(atlas, vec2<i32>(in.origin + t), 0).r;
}

fn tile_texel(in: VsOut) -> vec2<u32> {
    return vec2<u32>(clamp(in.uv, vec2<f32>(0.0), vec2<f32>(63.0)));
}

fn shade(in: VsOut, t: vec2<u32>, index: u32) -> AtmoResult {
    let flags = in.palette_flags.y;
    let p = in.palette_flags.x;
    let at = vec2<i32>(i32((p % PALETTES_PER_ROW) * 256u + index), i32(p / PALETTES_PER_ROW));
    let rgb = textureLoad(palettes, at, 0).rgb;
    var res: AtmoResult;
    res.srgb = rgb;
    res.puddle = 0.0;
    res.fog_alpha = 0.0;
    let mode = g.params.x;
    if (mode == 1u) {
        res.srgb = mix(rgb, debug_colour(flags), 0.6);
    } else if (mode == 2u && (flags & FLAT) != 0u) {
        res.srgb = mix(rgb, vec3<f32>(1.0, 0.0, 1.0), 0.6);
    } else if (atmo.params.x > 0.5) {
        res = apply_atmosphere_ex(rgb, in.world_pos, flags, in.ao, in.origin, t, p);
    }
    return res;
}

fn ssr_out(in: VsOut, res: AtmoResult) -> FsSsrOut {
    var out: FsSsrOut;
    out.color = vec4<f32>(res.srgb, 1.0);
    out.gbuf = vec4<f32>(encode_depth16(in.view_depth), res.puddle, 1.0 - res.fog_alpha);
    return out;
}

// Solid faces and see-through ones have entry points of their own: a shader
// with a `discard` anywhere in it makes the GPU shade faces that others then
// cover, and nearly every face is solid.

@fragment
fn fs_solid(in: VsOut) -> @location(0) vec4<f32> {
    let t = tile_texel(in);
    return vec4<f32>(shade(in, t, tile_index(in, t)).srgb, 1.0);
}

@fragment
fn fs_solid_ssr(in: VsOut) -> FsSsrOut {
    let t = tile_texel(in);
    return ssr_out(in, shade(in, t, tile_index(in, t)));
}

@fragment
fn fs_see_through(in: VsOut) -> @location(0) vec4<f32> {
    let t = tile_texel(in);
    let index = tile_index(in, t);
    if (index == 0u) {
        discard;
    }
    return vec4<f32>(shade(in, t, index).srgb, 1.0);
}

@fragment
fn fs_see_through_ssr(in: VsOut) -> FsSsrOut {
    let t = tile_texel(in);
    let index = tile_index(in, t);
    if (index == 0u) {
        discard;
    }
    return ssr_out(in, shade(in, t, index));
}
