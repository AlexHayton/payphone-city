// Leaves, grass clippings and dirt puffs kicked up by cars driving across grass.

struct Globals {
    view_proj: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> g: Globals;

struct VsIn {
    // xyz: world position; w: half-width in pixels.
    @location(0) pos_size: vec4<f32>,
    // x: alpha (0..1); y: kind (0 = dust puff, 1 = leaf, 2 = grass blade);
    // z: heading angle; w: length / width ratio.
    @location(1) props: vec4<f32>,
    // rgb: lit display colour; w: unused.
    @location(2) color: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) alpha: f32,
    @location(2) kind: f32,
    @location(3) color: vec3<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, inst: VsIn) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0,  1.0),
    );
    let c = corners[vid];
    let r = inst.pos_size.w;
    let dir = vec2<f32>(cos(inst.props.z), sin(inst.props.z));
    let perp = vec2<f32>(-dir.y, dir.x);
    let local_xy = dir * (c.x * r * inst.props.w) + perp * (c.y * r);
    // Slight tilt toward the camera so debris reads both top-down and angled.
    let world = inst.pos_size.xyz + vec3<f32>(local_xy, c.y * r * 0.25);

    var out: VsOut;
    out.clip = g.view_proj * vec4<f32>(world, 1.0);
    out.uv = c;
    out.alpha = inst.props.x;
    out.kind = inst.props.y;
    out.color = inst.color.rgb;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var a: f32;
    var col = in.color;
    if (in.kind < 0.5) {
        // Soft round dust puff.
        let d2 = dot(in.uv, in.uv);
        if (d2 >= 1.0) {
            discard;
        }
        let d = sqrt(d2);
        a = (1.0 - d) * (1.0 - d);
    } else {
        // Pointed lens outline along x: half-width 1 - x^2.
        let half_w = 1.0 - in.uv.x * in.uv.x;
        let edge = half_w - abs(in.uv.y);
        if (edge <= 0.0) {
            discard;
        }
        a = smoothstep(0.0, 0.12, edge);
        if (in.kind < 1.5) {
            // Leaf: darker midrib, one half catching a little more light.
            col *= mix(0.72, 1.0, smoothstep(0.02, 0.14, abs(in.uv.y)));
            col *= select(0.9, 1.08, in.uv.y > 0.0);
        } else {
            // Grass blade: lighter toward the tip.
            col *= 0.9 + 0.2 * (in.uv.x * 0.5 + 0.5);
        }
    }
    a *= in.alpha;
    if (a < 0.005) {
        discard;
    }
    return vec4<f32>(col, a);
}
