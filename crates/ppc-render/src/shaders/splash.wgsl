// Dynamic water splash & spray particles kicked up by cars driving through puddles.

struct SplashGlobals {
    view_proj: mat4x4<f32>,
    // xyz: camera eye in world pixels; w: unused.
    camera: vec4<f32>,
    // rgb: linear splash tint (sky + sun + lightning); w: global opacity scale.
    tint: vec4<f32>,
};

@group(0) @binding(0) var<uniform> g: SplashGlobals;

struct VsIn {
    // xyz: world position; w: radius in pixels.
    @location(0) pos_size: vec4<f32>,
    // x: alpha (0..1); y: kind (0 = soft spray mist, 1 = crisp droplet); z: stretch angle; w: stretch factor.
    @location(1) props: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) alpha: f32,
    @location(2) kind: f32,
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
    let center = inst.pos_size.xyz;
    let r = inst.pos_size.w;

    // Stretch along horizontal velocity direction for crisp directional spray.
    let ang = inst.props.z;
    let stretch = inst.props.w;
    let dir = vec2<f32>(cos(ang), sin(ang));
    let perp = vec2<f32>(-dir.y, dir.x);
    let local_xy = dir * (c.x * r * stretch) + perp * (c.y * r);
    // Tilt slightly toward the camera so spray reads cleanly both top-down and angled.
    let world = center + vec3<f32>(local_xy.x, local_xy.y, c.y * r * 0.25);

    var out: VsOut;
    out.clip = g.view_proj * vec4<f32>(world, 1.0);
    out.uv = c;
    out.alpha = inst.props.x;
    out.kind = inst.props.y;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let d2 = dot(in.uv, in.uv);
    if (d2 >= 1.0) {
        discard;
    }
    let d = sqrt(d2);
    // Soft feathery mist plume (kind 0) vs. crisp bright droplet bead (kind 1).
    let mist = (1.0 - d) * (1.0 - d);
    let droplet = smoothstep(1.0, 0.25, d);
    let shape = mix(mist, droplet, in.kind);
    let a = shape * in.alpha * g.tint.w;
    if (a < 0.005) {
        discard;
    }
    // Droplets catch a slightly brighter specular highlight than diffuse mist.
    let col = g.tint.rgb * mix(0.88, 1.25, in.kind);
    return vec4<f32>(col, a);
}
