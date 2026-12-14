// Separable tent PCF. Pair adjacent texels into one bilinear comparison.
// Fractional weights keep the kernel centred as the sun moves.
fn filtered_shadow(uv: vec2<f32>, depth: f32) -> f32 {
    let step_uv = atmo.params.z;
    let p = uv / step_uv - 0.5;
    let f = fract(p);
    let base = floor(p) + 0.5;
    let left = 3.0 - 2.0 * f;
    let right = 1.0 + 2.0 * f;
    let a = (2.0 - f) / left;
    let b = f / right;
    var sum = 0.0;
    if (atmo.occluder_info.z > 0.5) {
        // Five-wide tent, axis weights sum to nine.
        let u = (base - 2.0 + a) * step_uv;
        let v = (base + (2.0 + f) / 5.0) * step_uv;
        let w = (base + 2.0 + b) * step_uv;
        sum += left.x * left.y * textureSampleCompareLevel(shadow_map, shadow_sampler, u, depth);
        sum += 5.0 * left.y * textureSampleCompareLevel(shadow_map, shadow_sampler, vec2<f32>(v.x, u.y), depth);
        sum += right.x * left.y * textureSampleCompareLevel(shadow_map, shadow_sampler, vec2<f32>(w.x, u.y), depth);
        sum += left.x * 5.0 * textureSampleCompareLevel(shadow_map, shadow_sampler, vec2<f32>(u.x, v.y), depth);
        sum += 25.0 * textureSampleCompareLevel(shadow_map, shadow_sampler, v, depth);
        sum += right.x * 5.0 * textureSampleCompareLevel(shadow_map, shadow_sampler, vec2<f32>(w.x, v.y), depth);
        sum += left.x * right.y * textureSampleCompareLevel(shadow_map, shadow_sampler, vec2<f32>(u.x, w.y), depth);
        sum += 5.0 * right.y * textureSampleCompareLevel(shadow_map, shadow_sampler, vec2<f32>(v.x, w.y), depth);
        sum += right.x * right.y * textureSampleCompareLevel(shadow_map, shadow_sampler, w, depth);
        return sum / 81.0;
    }
    // Three-wide tent, axis weights sum to four.
    let u = (base - 1.0 + a) * step_uv;
    let v = (base + 1.0 + b) * step_uv;
    sum += left.x * left.y * textureSampleCompareLevel(shadow_map, shadow_sampler, u, depth);
    sum += right.x * left.y * textureSampleCompareLevel(shadow_map, shadow_sampler, vec2<f32>(v.x, u.y), depth);
    sum += left.x * right.y * textureSampleCompareLevel(shadow_map, shadow_sampler, vec2<f32>(u.x, v.y), depth);
    sum += right.x * right.y * textureSampleCompareLevel(shadow_map, shadow_sampler, v, depth);
    return sum / 16.0;
}
