// Screen-space reflections (SSR) for wet-road puddles during rainy/stormy weather.
//
// Reads the tonemapped scene colour texture and an Rgba8Unorm G-buffer:
//   - RG: 16-bit encoded linear view depth (clip.w in [0, SSR_MAX_DEPTH])
//   - B:  puddle mask (0..1 on paved road puddles; 0 on buildings, walls, sprites)
//   - A:  fog visibility (1.0 - fog_alpha)
//
// Uses only textureLoad and textureSampleLevel(..., 0.0) so all branches and
// raymarch loops remain WebGL2-safe under non-uniform control flow.

struct SsrUniform {
    view_proj: mat4x4<f32>,
    inv_view: mat4x4<f32>,
    // xyz: camera eye in map pixels; w: wetness.
    camera_eye: vec4<f32>,
    // x: 1 / P[0][0]; y: 1 / P[1][1]; z: rain_intensity; w: time (seconds % 3600).
    proj_info: vec4<f32>,
    // xy: viewport origin UV; zw: viewport size UV.
    viewport_uv: vec4<f32>,
    // xy: full texture size in pixels; zw: 1 / texture size.
    tex_size: vec4<f32>,
    // rgb: linear sky/fog colour; w: night_factor.
    sky_col: vec4<f32>,
    // x: reflection strength; y: SSR_MAX_DEPTH; z: lightning; w: unused.
    ssr_params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: SsrUniform;
@group(0) @binding(1) var scene_tex: texture_2d<f32>;
@group(0) @binding(2) var gbuf_tex: texture_2d<f32>;
@group(0) @binding(3) var lin_sampler: sampler;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_fullscreen(@builtin(vertex_index) vi: u32) -> VsOut {
    let x = f32((vi & 1u) << 2u) - 1.0;
    let y = f32((vi & 2u) << 1u) - 1.0;
    var out: VsOut;
    out.clip = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

fn decode_depth16(rg: vec2<f32>) -> f32 {
    let hi = round(rg.x * 255.0);
    let lo = round(rg.y * 255.0);
    let q = hi * 256.0 + lo;
    return (q / 65535.0) * u.ssr_params.y;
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
    let uv = f * f * (3.0 - 2.0 * f);
    let a = hash2(i);
    let b = hash2(i + vec2<i32>(1, 0));
    let c = hash2(i + vec2<i32>(0, 1));
    let d = hash2(i + vec2<i32>(1, 1));
    return mix(mix(a, b, uv.x), mix(c, d, uv.x), uv.y);
}

fn rain_ripples(world_xy: vec2<f32>, time: f32, cell_size: f32, seed_off: vec2<f32>) -> vec3<f32> {
    let p = world_xy / cell_size + seed_off;
    let cell_f = floor(p);
    let f = p - cell_f;
    let cell = vec2<i32>(cell_f);
    let h1 = hash2(cell);
    let h2 = hash2(cell + vec2<i32>(19, 47));
    let h3 = hash2(cell + vec2<i32>(73, 11));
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

fn interleaved_gradient_noise(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return pow(max(c, vec3<f32>(0.0)), vec3<f32>(2.2));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    return pow(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2));
}

fn sample_scene_linear(tex_uv: vec2<f32>, vp_min_uv: vec2<f32>, vp_max_uv: vec2<f32>) -> vec3<f32> {
    let uv = clamp(tex_uv, vp_min_uv, vp_max_uv);
    let s = textureSampleLevel(scene_tex, lin_sampler, uv, 0.0).rgb;
    return srgb_to_linear(s);
}

@fragment
fn fs_ssr(in: VsOut) -> @location(0) vec4<f32> {
    let tex_size = u.tex_size.xy;
    let max_pix = vec2<i32>(max(tex_size - vec2<f32>(1.0), vec2<f32>(0.0)));
    let pix = clamp(vec2<i32>(floor(in.uv * tex_size)), vec2<i32>(0), max_pix);
    let gbuf = textureLoad(gbuf_tex, pix, 0);
    let base_srgb = textureSampleLevel(scene_tex, lin_sampler, in.uv, 0.0).rgb;

    let puddle = gbuf.b;
    let vp_uv = (in.uv - u.viewport_uv.xy) / max(u.viewport_uv.zw, vec2<f32>(1e-5));
    if (puddle <= 0.005
        || vp_uv.x <= 0.0
        || vp_uv.x >= 1.0
        || vp_uv.y <= 0.0
        || vp_uv.y >= 1.0)
    {
        return vec4<f32>(base_srgb, 1.0);
    }

    let origin_depth = decode_depth16(gbuf.rg);
    if (origin_depth >= u.ssr_params.y - 1.0 || origin_depth <= 1.0) {
        return vec4<f32>(base_srgb, 1.0);
    }

    // Reconstruct world-space position from viewport NDC and linear view depth.
    let ndc = vec2<f32>(vp_uv.x * 2.0 - 1.0, 1.0 - vp_uv.y * 2.0);
    let view_pos = vec4<f32>(
        ndc.x * u.proj_info.x * origin_depth,
        ndc.y * u.proj_info.y * origin_depth,
        -origin_depth,
        1.0,
    );
    let world_pos = (u.inv_view * view_pos).xyz;

    // Perturb flat water surface normal with raindrop ripples and gentle surface undulation.
    let rain_intensity = u.proj_info.z;
    let time = u.proj_info.w;
    var ripple = vec3<f32>(0.0);
    if (rain_intensity > 0.01) {
        let r1 = rain_ripples(world_pos.xy, time, 28.0, vec2<f32>(0.0, 0.0));
        let r2 = rain_ripples(world_pos.xy, time * 1.18, 44.0, vec2<f32>(11.4, 29.2));
        ripple = (r1 + r2 * 0.8) * (puddle * rain_intensity);
    }
    let w_uv = world_pos.xy * 0.065 + vec2<f32>(time * 0.22, -time * 0.16);
    let w0 = value_noise(w_uv);
    let wx = value_noise(w_uv + vec2<f32>(0.35, 0.0)) - w0;
    let wy = value_noise(w_uv + vec2<f32>(0.0, 0.35)) - w0;
    let wave = vec2<f32>(wx, wy);

    let surf_n = normalize(vec3<f32>(ripple.xy * 0.08 + wave * 0.025, 1.0));
    let incident = normalize(world_pos - u.camera_eye.xyz);
    var refl_dir = reflect(incident, surf_n);
    if (refl_dir.z < 0.02) {
        refl_dir = normalize(vec3<f32>(refl_dir.xy, 0.02));
    }

    let ray_origin = world_pos + vec3<f32>(0.0, 0.0, 1.5);
    let cam_headroom = max(u.camera_eye.z - ray_origin.z - 28.0, 48.0);
    let t_max = clamp(min(380.0, cam_headroom) / max(refl_dir.z, 0.20), 140.0, 560.0);

    let half_texel = 0.5 * u.tex_size.zw;
    let vp_min_uv = u.viewport_uv.xy + half_texel;
    let vp_max_uv = u.viewport_uv.xy + u.viewport_uv.zw - half_texel;
    let vp_min_pix = clamp(vec2<i32>(floor(u.viewport_uv.xy * tex_size)), vec2<i32>(0), max_pix);
    let vp_max_pix = clamp(
        vec2<i32>(ceil((u.viewport_uv.xy + u.viewport_uv.zw) * tex_size)) - vec2<i32>(1),
        vp_min_pix,
        max_pix,
    );

    let jitter = interleaved_gradient_noise(vec2<f32>(pix));
    var prev_t = 0.0;
    var prev_ray_depth = origin_depth;
    var hit = false;
    var hit_t = t_max;
    var hit_tex_uv = in.uv;
    var hit_vp_uv = vp_uv;

    const STEPS: u32 = 28u;
    for (var i = 0u; i < STEPS; i += 1u) {
        let s = (f32(i) + jitter) / f32(STEPS);
        let t = 4.0 + (t_max - 4.0) * (0.28 * s + 0.72 * s * s);
        let q = ray_origin + refl_dir * t;
        let q_clip = u.view_proj * vec4<f32>(q, 1.0);
        if (q_clip.w <= 8.0) {
            break;
        }
        let q_ndc = q_clip.xy / q_clip.w;
        let q_vp_uv = vec2<f32>(q_ndc.x * 0.5 + 0.5, 0.5 - q_ndc.y * 0.5);
        if (q_vp_uv.x <= 0.0 || q_vp_uv.x >= 1.0 || q_vp_uv.y <= 0.0 || q_vp_uv.y >= 1.0) {
            break;
        }
        let q_tex_uv = u.viewport_uv.xy + q_vp_uv * u.viewport_uv.zw;
        let spix = clamp(vec2<i32>(floor(q_tex_uv * tex_size)), vp_min_pix, vp_max_pix);
        let scene_depth = decode_depth16(textureLoad(gbuf_tex, spix, 0).rg);
        let thickness = clamp(abs(q_clip.w - prev_ray_depth) * 1.9 + 20.0, 24.0, 60.0);

        if (scene_depth < u.ssr_params.y - 1.0) {
            let diff = q_clip.w - scene_depth;
            if (diff > 0.25 && diff < thickness) {
                var lo_t = prev_t;
                var hi_t = t;
                var best_tex_uv = q_tex_uv;
                var best_vp_uv = q_vp_uv;
                var best_t = t;
                var best_diff = diff;

                for (var b = 0u; b < 5u; b += 1u) {
                    let mid_t = 0.5 * (lo_t + hi_t);
                    let mq = ray_origin + refl_dir * mid_t;
                    let m_clip = u.view_proj * vec4<f32>(mq, 1.0);
                    if (m_clip.w <= 8.0) {
                        break;
                    }
                    let m_ndc = m_clip.xy / m_clip.w;
                    let m_vp_uv = vec2<f32>(m_ndc.x * 0.5 + 0.5, 0.5 - m_ndc.y * 0.5);
                    let m_tex_uv = u.viewport_uv.xy + m_vp_uv * u.viewport_uv.zw;
                    let mpix = clamp(vec2<i32>(floor(m_tex_uv * tex_size)), vp_min_pix, vp_max_pix);
                    let m_depth = decode_depth16(textureLoad(gbuf_tex, mpix, 0).rg);
                    let m_diff = m_clip.w - m_depth;
                    if (m_diff > 0.0) {
                        hi_t = mid_t;
                        best_t = mid_t;
                        best_tex_uv = m_tex_uv;
                        best_vp_uv = m_vp_uv;
                        best_diff = m_diff;
                    } else {
                        lo_t = mid_t;
                    }
                }

                if (abs(best_diff) < thickness && best_vp_uv.x > 0.0 && best_vp_uv.x < 1.0 && best_vp_uv.y > 0.0 && best_vp_uv.y < 1.0) {
                    hit = true;
                    hit_t = best_t;
                    hit_tex_uv = best_tex_uv;
                    hit_vp_uv = best_vp_uv;
                    break;
                }
            }
        }
        prev_t = t;
        prev_ray_depth = q_clip.w;
    }

    if (!hit) {
        return vec4<f32>(base_srgb, 1.0);
    }

    let edge_dist = min(min(hit_vp_uv.x, 1.0 - hit_vp_uv.x), min(hit_vp_uv.y, 1.0 - hit_vp_uv.y));
    let edge_fade = smoothstep(0.0, 0.08, edge_dist);
    let dist_frac = clamp(hit_t / t_max, 0.0, 1.0);
    let dist_fade = 1.0 - smoothstep(0.75, 1.0, dist_frac);
    let hit_conf = edge_fade * dist_fade;
    if (hit_conf <= 0.005) {
        return vec4<f32>(base_srgb, 1.0);
    }

    // Distance- and ripple-scaled 5-tap reflection sampling in linear colour space.
    let blur_px = 0.45 + dist_frac * 1.45 + clamp(ripple.z, 0.0, 1.0) * 1.2;
    let off = vec2<f32>(blur_px) * u.tex_size.zw;
    var refl_lin = sample_scene_linear(hit_tex_uv, vp_min_uv, vp_max_uv) * 0.40;
    refl_lin += sample_scene_linear(hit_tex_uv + vec2<f32>( off.x,  0.0), vp_min_uv, vp_max_uv) * 0.15;
    refl_lin += sample_scene_linear(hit_tex_uv + vec2<f32>(-off.x,  0.0), vp_min_uv, vp_max_uv) * 0.15;
    refl_lin += sample_scene_linear(hit_tex_uv + vec2<f32>( 0.0,  off.y), vp_min_uv, vp_max_uv) * 0.15;
    refl_lin += sample_scene_linear(hit_tex_uv + vec2<f32>( 0.0, -off.y), vp_min_uv, vp_max_uv) * 0.15;

    // Slight nighttime emissive boost so streetlights, sirens, and neon reflections pop on wet asphalt.
    let night = u.sky_col.w;
    let refl_luma = dot(refl_lin, vec3<f32>(0.2126, 0.7152, 0.0722));
    let emissive_boost = 1.0 + night * (0.18 + 0.35 * smoothstep(0.35, 0.90, refl_luma));
    refl_lin *= emissive_boost;

    let ndotv = max(dot(surf_n, -incident), 0.0);
    let fresnel = clamp(0.42 + 0.38 * pow(1.0 - ndotv, 1.8), 0.0, 0.80);
    let fog_vis = clamp(gbuf.a, 0.0, 1.0);
    let weight = clamp(puddle * fresnel * hit_conf * fog_vis * u.ssr_params.x, 0.0, 0.82);

    let base_lin = srgb_to_linear(base_srgb);
    let out_lin = mix(base_lin, refl_lin, weight);
    return vec4<f32>(linear_to_srgb(out_lin), 1.0);
}

