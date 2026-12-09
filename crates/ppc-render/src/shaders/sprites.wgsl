// Sprites as instanced quads lying flat at their height, palette-indexed,
// with optional sun lighting, building-shadow reception, and fog.
//
// After Carnage3D gamedata/shaders/sprites.glsl (MIT, (c) 2019 jericho).
// Colour 0 is transparent. Every read is a textureLoad.

struct Globals {
    view_proj: mat4x4<f32>,
    // xyz: eye in map pixels.
    camera: vec4<f32>,
};

struct Atmosphere {
    light_view_proj: mat4x4<f32>,
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    ambient_color: vec4<f32>,
    fog_color: vec4<f32>,
    params: vec4<f32>,
    weather: vec4<f32>,
    lights_pos: array<vec4<f32>, 24>,
    lights_col: array<vec4<f32>, 24>,
    lights_dir: array<vec4<f32>, 24>,
    occluder_info: vec4<f32>,
    occluders: array<vec4<f32>, 48>,
};

@group(0) @binding(0) var<uniform> g: Globals;
// 8-bit sprites, shelf-packed.
@group(0) @binding(1) var atlas: texture_2d<u32>;
// RGBA palettes, 8 per row (shared with the city).
@group(0) @binding(2) var palettes: texture_2d<f32>;

@group(1) @binding(0) var<uniform> atmo: Atmosphere;
@group(1) @binding(1) var shadow_map: texture_depth_2d;
@group(1) @binding(2) var shadow_sampler: sampler_comparison;
@group(1) @binding(3) var heightmap: texture_2d<u32>;

const PALETTES_PER_ROW: u32 = 8u;
const FLAG_SHADOW: u32 = 1u;
const FLAG_UNLIT: u32 = 2u;
const FLAG_CAR: u32 = 4u;
const SSR_MAX_DEPTH: f32 = 6144.0;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    // Texels from the sprite's top-left.
    @location(0) uv: vec2<f32>,
    // Atlas rectangle: x, y, width, height.
    @location(1) @interpolate(flat) rect: vec4<u32>,
    @location(2) @interpolate(flat) palette: u32,
    @location(3) @interpolate(flat) flags: u32,
    @location(4) world_pos: vec3<f32>,
    // Normalised local sprite coordinates (-1..1).
    @location(5) local_uv: vec2<f32>,
    // (sin(draw_angle), cos(draw_angle)) for rotating car normals to world space.
    @location(6) @interpolate(flat) rot_sc: vec2<f32>,
    // World xy centre of this sprite instance (for self-headlight exclusion).
    @location(7) @interpolate(flat) sprite_center: vec2<f32>,
    // Virtual 3D height depth for reflecting flat sprites in adjacent puddles.
    @location(8) ssr_depth: f32,
};

@vertex
fn vs_main(
    @builtin(vertex_index) vi: u32,
    // Centre in map pixels, then clockwise rotation in radians.
    @location(0) pos: vec4<f32>,
    @location(1) rect: vec4<u32>,
    @location(2) palette_flags: vec2<u32>,
) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
    );
    let c = corners[vi];
    let size = vec2<f32>(rect.zw);
    // Sprite space: x right, y down (south); unrotated, the sprite points north.
    let local = (c - vec2<f32>(0.5)) * size;
    let s = sin(pos.w);
    let k = cos(pos.w);
    let turned = vec2<f32>(local.x * k - local.y * s, local.x * s + local.y * k);
    let base_world = vec3<f32>(pos.xy + turned, pos.z);
    // A pixel towards the eye, so a sprite on the ground wins against it.
    let world = base_world + normalize(g.camera.xyz - base_world);
    var out: VsOut;
    out.clip = g.view_proj * vec4<f32>(world, 1.0);
    out.uv = c * size;
    out.rect = rect;
    out.palette = palette_flags.x;
    out.flags = palette_flags.y;
    out.world_pos = base_world;
    out.local_uv = (c - vec2<f32>(0.5)) * 2.0;
    out.rot_sc = vec2<f32>(s, k);
    out.sprite_center = pos.xy;
    let is_car_v = (palette_flags.y & FLAG_CAR) != 0u;
    let is_unlit_v = (palette_flags.y & FLAG_UNLIT) != 0u;
    let virt_h = select(select(14.0, 24.0, is_unlit_v), 22.0, is_car_v);
    let virt_world = base_world + vec3<f32>(0.0, 0.0, virt_h);
    out.ssr_depth = max((g.view_proj * vec4<f32>(virt_world, 1.0)).w, 4.0);
    return out;
}

fn sample_shadow(world_pos: vec3<f32>) -> f32 {
    if (atmo.sun_color.w <= 0.001) {
        return 1.0;
    }
    let light_clip = atmo.light_view_proj * vec4<f32>(world_pos + vec3<f32>(0.0, 0.0, 2.0), 1.0);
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
    let bank = smoothstep(0.30, 0.78, n);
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

fn sample_sprite_luma(rect: vec4<u32>, t: vec2<u32>, pal: u32, fallback: f32) -> f32 {
    let idx = textureLoad(atlas, vec2<i32>(rect.xy + t), 0).r;
    if (idx == 0u) {
        return fallback;
    }
    let at = vec2<i32>(i32((pal % PALETTES_PER_ROW) * 256u + idx), i32(pal / PALETTES_PER_ROW));
    let c = textureLoad(palettes, at, 0).rgb;
    return dot(c, vec3<f32>(0.299, 0.587, 0.114));
}

fn car_world_normal(in: VsOut, t: vec2<u32>, center_luma: f32) -> vec3<f32> {
    // Smooth curved car body normal (roof/hood crown tapering toward sides & bumpers).
    var local_n = vec3<f32>(in.local_uv.x * 0.58, in.local_uv.y * 0.40, 1.0);
    // Subtle luminance micro-normal from sprite art (windshield/hood ridges).
    if (atmo.weather.y > 0.5) {
        let max_x = select(0u, in.rect.z - 1u, in.rect.z > 0u);
        let max_y = select(0u, in.rect.w - 1u, in.rect.w > 0u);
        let tl = vec2<u32>(select(0u, t.x - 1u, t.x > 0u), t.y);
        let tr = vec2<u32>(min(t.x + 1u, max_x), t.y);
        let tu = vec2<u32>(t.x, select(0u, t.y - 1u, t.y > 0u));
        let td = vec2<u32>(t.x, min(t.y + 1u, max_y));
        let gx = clamp(
            sample_sprite_luma(in.rect, tr, in.palette, center_luma)
                - sample_sprite_luma(in.rect, tl, in.palette, center_luma),
            -0.30,
            0.30,
        );
        let gy = clamp(
            sample_sprite_luma(in.rect, td, in.palette, center_luma)
                - sample_sprite_luma(in.rect, tu, in.palette, center_luma),
            -0.30,
            0.30,
        );
        local_n.x -= gx * 0.45;
        local_n.y -= gy * 0.45;
    }
    local_n = normalize(local_n);
    let s = in.rot_sc.x;
    let k = in.rot_sc.y;
    let wx = local_n.x * k - local_n.y * s;
    let wy = local_n.x * s + local_n.y * k;
    return normalize(vec3<f32>(wx, wy, local_n.z));
}

fn pseudo_env_reflection(refl: vec3<f32>, world_pos: vec3<f32>, shadow: f32) -> vec3<f32> {
    // World-space scrolling phase so passing buildings & sky visibly glide
    // across the car's hood, roof, and windshield as it drives.
    let coord = refl.xy * 2.2 + world_pos.xy * 0.014;
    let streak_a = value_noise(coord * vec2<f32>(1.6, 0.75));
    let streak_b = value_noise(coord * vec2<f32>(0.75, 1.8) + vec2<f32>(7.3, 3.1));
    let skyline = smoothstep(0.32, 0.78, streak_a * 0.55 + streak_b * 0.45);

    let sky_col = atmo.ambient_color.rgb * 1.45 + atmo.sun_color.rgb * (0.28 * atmo.sun_dir.w);
    let canyon_col = atmo.ambient_color.rgb * 0.45;
    let env = mix(canyon_col, sky_col, skyline * clamp(refl.z * 0.8 + 0.35, 0.0, 1.0));
    return env * mix(0.55, 1.0, shadow);
}

fn apply_atmosphere(srgb: vec3<f32>, in: VsOut, t: vec2<u32>) -> vec3<f32> {
    let albedo = pow(max(srgb, vec3<f32>(0.0)), vec3<f32>(2.2));
    let is_car = (in.flags & FLAG_CAR) != 0u;
    let center_luma = dot(srgb, vec3<f32>(0.299, 0.587, 0.114));
    let n = select(vec3<f32>(0.0, 0.0, 1.0), car_world_normal(in, t, center_luma), is_car);
    let view_dir = normalize(g.camera.xyz - in.world_pos);

    let ndotl = max(dot(n, atmo.sun_dir.xyz), 0.0);
    let shadow = sample_shadow(in.world_pos);
    var diffuse = atmo.ambient_color.rgb * 1.10
        + atmo.sun_color.rgb * (atmo.sun_dir.w * ndotl * shadow);
    var spec = vec3<f32>(0.0);

    if (is_car) {
        let wetness = atmo.weather.x;
        let ndotv = max(dot(n, view_dir), 0.0);
        let fresnel = (0.04 + 0.22 * pow(1.0 - ndotv, 3.0)) * (1.0 + wetness * 0.45);
        let refl = reflect(-view_dir, n);
        spec += pseudo_env_reflection(refl, in.world_pos, shadow) * fresnel;

        // Subtle sun/moon clearcoat sheen sliding across roof & hood.
        let h_sun = normalize(atmo.sun_dir.xyz + view_dir);
        let s_sun = pow(max(dot(n, h_sun), 0.0), 64.0) * shadow * atmo.sun_dir.w;
        spec += atmo.sun_color.rgb * s_sun * (0.16 + wetness * 0.14);
    }

    let light_count = u32(atmo.weather.z + 0.5);
    for (var i = 0u; i < 24u; i += 1u) {
        if (i >= light_count) {
            break;
        }
        let lp = atmo.lights_pos[i];
        let to_l = lp.xyz - in.world_pos;
        let d2 = dot(to_l, to_l);
        let r2 = lp.w * lp.w;
        if (d2 >= r2) {
            continue;
        }
        let d = sqrt(d2);
        var cone_mask = 1.0;
        let lcone = atmo.lights_dir[i];
        if (lcone.z > -0.99) {
            // Skip the spotlight originating from this car itself so its own
            // bonnet is never washed out by its headlamps, while other cars'
            // headlights still illuminate it.
            if (is_car) {
                let car_fwd = vec2<f32>(-in.rot_sc.x, in.rot_sc.y);
                let rel_lp = lp.xy - in.sprite_center;
                if (dot(rel_lp, rel_lp) < 26.0 * 26.0 && dot(lcone.xy, car_fwd) > 0.7) {
                    continue;
                }
            }
            let from_l = in.world_pos.xy - lp.xy;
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
        let att = 1.0 - d / lp.w;
        let falloff = att * att * cone_mask;
        let lc = atmo.lights_col[i].rgb;
        diffuse += lc * (falloff * 0.85);
        if (is_car) {
            let ldir = to_l / max(d, 0.001);
            let h = normalize(ldir + view_dir);
            let s = pow(max(dot(n, h), 0.0), 32.0);
            spec += lc * (falloff * s * (0.65 + atmo.weather.x * 0.35));
        }
    }

    var lit = albedo * diffuse + spec;

    let fog = drifting_fog(in.world_pos, shadow);
    if (fog.x > 0.001) {
        lit = mix(lit, atmo.fog_color.rgb * fog.y, fog.x);
    }

    let mapped = tonemap_aces(lit);
    return pow(mapped, vec3<f32>(1.0 / 2.2));
}

fn encode_depth16(linear_depth: f32) -> vec2<f32> {
    let q = round(clamp(linear_depth / SSR_MAX_DEPTH, 0.0, 1.0) * 65535.0);
    let hi = floor(q / 256.0);
    let lo = q - hi * 256.0;
    return vec2<f32>(hi / 255.0, lo / 255.0);
}

fn shade_sprite(in: VsOut) -> vec4<f32> {
    let max_t = vec2<f32>(in.rect.zw) - vec2<f32>(1.0);
    let t = vec2<u32>(clamp(in.uv, vec2<f32>(0.0), max_t));
    let index = textureLoad(atlas, vec2<i32>(in.rect.xy + t), 0).r;
    if (index == 0u) {
        discard;
    }
    if ((in.flags & FLAG_SHADOW) != 0u) {
        if (atmo.params.x > 0.5) {
            let sun_vis = sample_shadow(in.world_pos);
            let alpha = 0.44 * clamp(atmo.sun_color.w, 0.18, 1.0) * mix(0.32, 1.0, sun_vis);
            return vec4<f32>(0.0, 0.0, 0.0, alpha);
        }
        return vec4<f32>(0.0, 0.0, 0.0, 0.42);
    }
    let p = in.palette;
    let at = vec2<i32>(i32((p % PALETTES_PER_ROW) * 256u + index), i32(p / PALETTES_PER_ROW));
    var rgb = textureLoad(palettes, at, 0).rgb;
    if (atmo.params.x > 0.5 && (in.flags & FLAG_UNLIT) == 0u) {
        rgb = apply_atmosphere(rgb, in, t);
    }
    return vec4<f32>(rgb, 1.0);
}

struct FsSsrOut {
    @location(0) color: vec4<f32>,
    @location(1) gbuf: vec4<f32>,
};

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return shade_sprite(in);
}

@fragment
fn fs_main_ssr(in: VsOut) -> FsSsrOut {
    var out: FsSsrOut;
    out.color = shade_sprite(in);
    out.gbuf = vec4<f32>(encode_depth16(in.ssr_depth), 0.0, 1.0);
    return out;
}

@fragment
fn fs_main_ssr_shadow(in: VsOut) -> FsSsrOut {
    var out: FsSsrOut;
    out.color = shade_sprite(in);
    out.gbuf = vec4<f32>(0.0);
    return out;
}
