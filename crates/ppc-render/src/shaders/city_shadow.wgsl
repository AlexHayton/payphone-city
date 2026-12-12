// Depth-only shadow pass for the city mesh.
//
// Solid faces need only their depth, so they have no fragment shader;
// see-through ones are cut out.
//
// Reuses the city's bind group 0 (for alpha-cutout flat blocks) and takes
// the atmosphere uniform at bind group 1.

struct Globals {
    view_proj: mat4x4<f32>,
    camera: vec4<f32>,
    params: vec4<u32>,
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
    occluders: array<vec4<f32>, 192>,
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var atlas: texture_2d<u32>;
@group(0) @binding(2) var palettes: texture_2d<f32>;
@group(0) @binding(3) var anim: texture_2d<u32>;
@group(0) @binding(4) var tile_palettes: texture_2d<u32>;

@group(1) @binding(0) var<uniform> atmo: Atmosphere;

const TABLE_WIDTH: u32 = 256u;
const TILES_PER_ROW: u32 = 32u;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) origin: vec2<u32>,
};

fn table_at(i: u32) -> vec2<i32> {
    return vec2<i32>(i32(i % TABLE_WIDTH), i32(i / TABLE_WIDTH));
}

@vertex
fn vs_solid(@location(0) pos: vec4<u32>) -> @builtin(position) vec4<f32> {
    return atmo.light_view_proj * vec4<f32>(vec3<f32>(pos.xyz), 1.0);
}

@vertex
fn vs_see_through(@location(0) pos: vec4<u32>, @location(1) attr: vec4<u32>) -> VsOut {
    let world = vec3<f32>(pos.xyz);
    let tile = textureLoad(anim, table_at(pos.w), 0).r;
    var out: VsOut;
    out.clip = atmo.light_view_proj * vec4<f32>(world, 1.0);
    out.uv = vec2<f32>(attr.xy);
    out.origin = vec2<u32>((tile % TILES_PER_ROW) * 64u, (tile / TILES_PER_ROW) * 64u);
    return out;
}

@fragment
fn fs_see_through(in: VsOut) {
    let t = vec2<u32>(clamp(in.uv, vec2<f32>(0.0), vec2<f32>(63.0)));
    if (textureLoad(atlas, vec2<i32>(in.origin + t), 0).r == 0u) {
        discard;
    }
}
