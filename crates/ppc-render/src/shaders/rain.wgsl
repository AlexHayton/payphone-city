// 3D parallax rain streaks generated procedurally from instance_index.
//
// Each drop wraps inside a world-anchored 3D box around the camera so driving
// creates natural parallax past skyscrapers, and depth-testing against the
// city buffer lets taller rooftops occlude lower drops cleanly.

struct RainGlobals {
    view_proj: mat4x4<f32>,
    // xyz: camera eye in map pixels; w: render time in seconds.
    camera_time: vec4<f32>,
    // x: intensity (0..1); y: box half-extent xy; z: box height; w: wind strength.
    params: vec4<f32>,
    // rgb: rain streak tint; w: base opacity.
    color: vec4<f32>,
};

@group(0) @binding(0) var<uniform> r: RainGlobals;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) alpha: f32,
};

fn hash11(n: f32) -> f32 {
    return fract(sin(n * 127.1 + 311.7) * 43758.5453123);
}

fn hash31(n: f32) -> vec3<f32> {
    return vec3<f32>(
        hash11(n * 1.13 + 0.17),
        hash11(n * 2.31 + 19.41),
        hash11(n * 3.77 + 73.19),
    );
}

@vertex
fn vs_main(
    @builtin(vertex_index) vi: u32,
    @builtin(instance_index) ii: u32,
) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, 0.0), vec2<f32>( 1.0, 0.0), vec2<f32>( 1.0, 1.0),
        vec2<f32>(-1.0, 0.0), vec2<f32>( 1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let c = corners[vi];
    let seed = hash31(f32(ii) + 1.0);

    let half_xy = r.params.y;
    let span_xy = half_xy * 2.0;
    let box_h = r.params.z;
    let t = r.camera_time.w;
    let wind = r.params.w;

    // World-anchored wrapping volume centred on the camera.
    let speed = mix(520.0, 820.0, seed.z);
    let wind_x = wind * 95.0;
    let wind_y = wind * 140.0;

    let raw_x = seed.x * span_xy + t * wind_x;
    let raw_y = seed.y * span_xy + t * wind_y;
    let raw_z = seed.z * box_h - t * speed;

    let min_xy = r.camera_time.xy - vec2<f32>(half_xy);
    let wx = min_xy.x + ((raw_x - min_xy.x) % span_xy + span_xy) % span_xy;
    let wy = min_xy.y + ((raw_y - min_xy.y) % span_xy + span_xy) % span_xy;
    let wz = 110.0 + ((raw_z % box_h) + box_h) % box_h;

    let head = vec3<f32>(wx, wy, wz);
    // Streak vector trailing behind the falling drop (up and against wind).
    let streak_len = mix(18.0, 34.0, seed.x);
    let fall_dir = normalize(vec3<f32>(wind_x, wind_y, -speed));
    let tail = head - fall_dir * streak_len;

    // Billboard width perpendicular to both the streak and the view ray.
    let to_eye = normalize(r.camera_time.xyz - head);
    var side = cross(fall_dir, to_eye);
    if (length(side) < 0.001) {
        side = vec3<f32>(1.0, 0.0, 0.0);
    } else {
        side = normalize(side);
    }
    let width = mix(0.65, 1.15, seed.y);
    let world = mix(head, tail, c.y) + side * (c.x * width);

    var out: VsOut;
    out.clip = r.view_proj * vec4<f32>(world, 1.0);
    out.uv = vec2<f32>(c.x, c.y);
    // Fade near the very top/bottom of the volume so drops never pop in abruptly.
    let height_fade = smoothstep(110.0, 150.0, wz) * smoothstep(110.0 + box_h, 110.0 + box_h - 45.0, wz);
    out.alpha = r.color.w * r.params.x * height_fade * mix(0.55, 1.0, seed.y);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // Soft tapered streak: brightest near the falling head, fading cleanly at edges.
    let across = 1.0 - abs(in.uv.x);
    let along = smoothstep(0.0, 0.25, in.uv.y) * (1.0 - in.uv.y);
    let a = across * across * along * in.alpha;
    if (a <= 0.005) {
        discard;
    }
    return vec4<f32>(r.color.rgb, a);
}
