// Fullscreen post-processing: selective bloom (bright-pass extract +
// separable 9-tap Gaussian blur) and final composite with subtle vignette
// and time-of-day / weather colour grading.
//
// Drawn onto the swapchain *before* the 2D HUD so pixel fonts and arrows stay
// razor-sharp.

struct PostUniform {
    // x: bloom threshold; y: bloom knee; z: bloom strength; w: vignette strength.
    bloom_vignette: vec4<f32>,
    // xy: blur step direction (texel_x, 0) or (0, texel_y); z: saturation; w: contrast.
    blur_grade: vec4<f32>,
    // rgb: subtle highlight/midtone tint; w: night_factor.
    tint: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: PostUniform;
@group(0) @binding(1) var src_tex: texture_2d<f32>;
@group(0) @binding(2) var aux_tex: texture_2d<f32>;
@group(0) @binding(3) var lin_sampler: sampler;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_fullscreen(@builtin(vertex_index) vi: u32) -> VsOut {
    // Fullscreen triangle covering NDC (-1..3, -1..3).
    let x = f32((vi & 1u) << 2u) - 1.0;
    let y = f32((vi & 2u) << 1u) - 1.0;
    var out: VsOut;
    out.clip = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// Pass 1: extract bright highlights (headlights, streetlights, sirens, fires)
// into a quarter-resolution bloom buffer.
@fragment
fn fs_extract(in: VsOut) -> @location(0) vec4<f32> {
    let step = u.blur_grade.xy;
    let c0 = textureSample(src_tex, lin_sampler, in.uv + vec2<f32>(-step.x, -step.y)).rgb;
    let c1 = textureSample(src_tex, lin_sampler, in.uv + vec2<f32>( step.x, -step.y)).rgb;
    let c2 = textureSample(src_tex, lin_sampler, in.uv + vec2<f32>(-step.x,  step.y)).rgb;
    let c3 = textureSample(src_tex, lin_sampler, in.uv + vec2<f32>( step.x,  step.y)).rgb;
    let srgb = (c0 + c1 + c2 + c3) * 0.25;
    let lin = pow(max(srgb, vec3<f32>(0.0)), vec3<f32>(2.2));

    // Use max channel + luma blend so saturated red/blue sirens and green
    // traffic lights bloom vividly even when their raw luminance is modest.
    let br = max(luma(lin), max(lin.r, max(lin.g, lin.b)) * 0.82);
    let thresh = u.bloom_vignette.x;
    let knee = max(u.bloom_vignette.y, 0.001);
    let soft = clamp(br - thresh + knee, 0.0, 2.0 * knee);
    let contrib = max(br - thresh, (soft * soft) / (4.0 * knee)) / max(br, 0.0001);
    return vec4<f32>(lin * contrib, 1.0);
}

// Pass 2 & 3: separable 9-tap Gaussian blur (horizontal, then vertical).
@fragment
fn fs_blur(in: VsOut) -> @location(0) vec4<f32> {
    let dir = u.blur_grade.xy;
    var sum = textureSample(src_tex, lin_sampler, in.uv).rgb * 0.227027;
    sum += textureSample(src_tex, lin_sampler, in.uv + dir * 1.384615).rgb * 0.316216;
    sum += textureSample(src_tex, lin_sampler, in.uv - dir * 1.384615).rgb * 0.316216;
    sum += textureSample(src_tex, lin_sampler, in.uv + dir * 3.230769).rgb * 0.070270;
    sum += textureSample(src_tex, lin_sampler, in.uv - dir * 3.230769).rgb * 0.070270;
    return vec4<f32>(sum, 1.0);
}

fn soft_clip(x: vec3<f32>) -> vec3<f32> {
    // Preserve darks and midtones 1:1; smoothly compress only highlights > 0.85.
    let knee = vec3<f32>(0.85);
    let over = max(x - knee, vec3<f32>(0.0));
    return min(x, knee) + (over / (over + vec3<f32>(1.0))) * (vec3<f32>(1.0) - knee);
}

// Pass 4: composite crisp scene + soft bloom + subtle grading & vignette.
@fragment
fn fs_composite(in: VsOut) -> @location(0) vec4<f32> {
    let scene_srgb = textureSample(src_tex, lin_sampler, in.uv).rgb;
    let bloom_lin = textureSample(aux_tex, lin_sampler, in.uv).rgb;

    var col = pow(max(scene_srgb, vec3<f32>(0.0)), vec3<f32>(2.2));
    // Add selective bloom glow.
    col += bloom_lin * u.bloom_vignette.z;

    // Subtle time-of-day / weather colour grade.
    let sat = u.blur_grade.z;
    let contrast = u.blur_grade.w;
    let g = vec3<f32>(luma(col));
    col = mix(g, col, sat);
    col = max(col * u.tint.rgb, vec3<f32>(0.0));
    col = pow(col, vec3<f32>(contrast));

    let mapped = soft_clip(col);
    let out_srgb = pow(clamp(mapped, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2));
    return vec4<f32>(out_srgb, 1.0);
}
