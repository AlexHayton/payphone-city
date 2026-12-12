// Additive dynamic light splats: car headlights (twin cones), taillights,
// streetlights, traffic light halos, emergency siren strobes, fires, and
// explosions — with real-time building shadows via a 256x256 city heightmap.

struct Globals {
    view_proj: mat4x4<f32>,
    camera: vec4<f32>,
};

@group(0) @binding(0) var<uniform> g: Globals;
// 256x256 city column heightmap in layers (0..6, 64 px per layer).
@group(0) @binding(1) var heightmap: texture_2d<u32>;
// Procedural 128x128 twin-beam automotive headlight stencil/gobo texture.
@group(0) @binding(2) var headlight_gobo: texture_2d<f32>;
@group(0) @binding(3) var gobo_sampler: sampler;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    // Local quad coordinates in -1..1.
    @location(0) local: vec2<f32>,
    // Linear RGB * intensity.
    @location(1) @interpolate(flat) color: vec3<f32>,
    // xy: forward unit dir; z: cos(half_angle) (<= -1 for radial); w: edge softness.
    @location(2) @interpolate(flat) cone: vec4<f32>,
    // Light origin in world pixels.
    @location(3) @interpolate(flat) origin_pos: vec3<f32>,
    // Fragment position in world pixels.
    @location(4) world_pos: vec3<f32>,
};

@vertex
fn vs_main(
    @builtin(vertex_index) vi: u32,
    // xyz: world centre in map pixels; w: quad half-size (radius).
    @location(0) pos_radius: vec4<f32>,
    // rgb: linear colour; w: intensity.
    @location(1) color_intensity: vec4<f32>,
    // xy: forward unit dir; z: cos(half_angle) (<= -1 for omni); w: cone softness.
    @location(2) dir_cone: vec4<f32>,
    // xy: climb per map pixel east and south (a beam along a ramp).
    @location(3) rise: vec4<f32>,
) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>( 1.0, -1.0), vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>( 1.0,  1.0), vec2<f32>(-1.0,  1.0),
    );
    let c = corners[vi];
    let radius = pos_radius.w;
    let offset = c * radius;
    let base_world = vec3<f32>(pos_radius.xy + offset, pos_radius.z + dot(offset, rise.xy));
    // Lift slightly toward the eye so ground lights don't z-fight with roads.
    let world = base_world + normalize(g.camera.xyz - base_world) * 1.5;

    var out: VsOut;
    out.clip = g.view_proj * vec4<f32>(world, 1.0);
    out.local = c;
    out.color = color_intensity.rgb * color_intensity.w;
    out.cone = dir_cone;
    out.origin_pos = pos_radius.xyz;
    out.world_pos = base_world;
    return out;
}

// March along the 2D/3D segment from light origin to fragment against the
// 256x256 city heightmap so headlights, streetlights, and sirens cast real
// shadows behind buildings and around street corners.
fn heightmap_visibility(origin: vec3<f32>, dst: vec3<f32>) -> f32 {
    let ray_z = max(origin.z, dst.z) + 14.0;
    var vis = 1.0;
    for (var i = 1u; i <= 10u; i += 1u) {
        let t = f32(i) * 0.092;
        let s = mix(origin.xy, dst.xy, t);
        let cell = vec2<i32>(clamp(floor(s / 64.0), vec2<f32>(0.0), vec2<f32>(255.0)));
        let col_h = f32(textureLoad(heightmap, cell, 0).r) * 64.0;
        if (col_h > ray_z) {
            // Soft penumbra on single grazing hit, full shadow inside a building.
            vis *= 0.22;
            if (vis < 0.04) {
                return 0.0;
            }
        }
    }
    return vis;
}

fn shade_light(in: VsOut) -> vec4<f32> {
    let dist = length(in.local);
    if (dist >= 1.0) {
        discard;
    }
    // Smooth quadratic radial falloff.
    let radial = (1.0 - dist) * (1.0 - dist);
    var falloff = radial;

    // Spotlight cone (when cone.z > -0.99): sample the procedural twin-beam
    // automotive headlight gobo texture, masked by the car sprite stencil so
    // the beams emerge cleanly from behind the painted front bumper.
    if (in.cone.z > -0.99) {
        let fwd = in.cone.xy;
        let right = vec2<f32>(-fwd.y, fwd.x);
        let fwd_d = dot(in.local, fwd);
        if (fwd_d <= 0.0 || fwd_d >= 1.0) {
            discard;
        }
        let side_d = dot(in.local, right);
        let u = side_d / 0.56 + 0.5;
        if (u <= 0.0 || u >= 1.0) {
            discard;
        }
        falloff = textureSampleLevel(headlight_gobo, gobo_sampler, vec2<f32>(u, fwd_d), 0.0).r;
    }

    if (falloff <= 0.002) {
        discard;
    }

    // Raymarch building occlusion outside the immediate bulb core.
    if (dist > 0.12) {
        let vis = heightmap_visibility(in.origin_pos, in.world_pos);
        if (vis <= 0.005) {
            discard;
        }
        falloff *= vis;
    }

    let rgb = in.color * falloff;
    return vec4<f32>(rgb, 1.0);
}

struct FsSsrOut {
    @location(0) color: vec4<f32>,
    @location(1) gbuf: vec4<f32>,
};

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return shade_light(in);
}

@fragment
fn fs_main_ssr(in: VsOut) -> FsSsrOut {
    var out: FsSsrOut;
    out.color = shade_light(in);
    out.gbuf = vec4<f32>(0.0);
    return out;
}
