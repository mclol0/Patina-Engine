struct BloomParams {
    anchor: vec2<i32>,
    density: i32,
    threshold: f32,
    down_offset: f32,
    up_offset: f32,
    _pad: vec2<f32>,
};

@group(0) @binding(1) var<uniform> bloom: BloomParams;
@group(1) @binding(0) var bloom_src: texture_2d<f32>;
@group(1) @binding(1) var bloom_linear: sampler;

fn bloom_tap(texel: vec2<f32>, inv_size: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(bloom_src, bloom_linear, texel * inv_size, 0.0).rgb;
}

// L0 texel j = one logical px of the world-anchored grid: averages its D x D scene texels,
// keeping only texels brighter than the threshold (read from PostTarget, so lights count).
@fragment
fn fs_bloom_bright(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let j = vec2<i32>(floor(frag.xy));
    let d = max(bloom.density, 1);
    var sum = vec3<f32>(0.0);
    for (var dy = 0; dy < d; dy += 1) {
        for (var dx = 0; dx < d; dx += 1) {
            let t = j * d - bloom.anchor + vec2<i32>(dx, dy);
            let p = vec2<i32>(floor(post_texel_to_pixel(vec2<f32>(t) + vec2<f32>(0.5))));
            if (post_is_visible(p)) {
                let c = textureLoad(bloom_src, p, 0).rgb;
                if (luma601(c) > bloom.threshold) {
                    sum += c;
                }
            }
        }
    }
    return vec4<f32>(sum / f32(d * d), 1.0);
}

// Dual-filter downsample: dest texel centre = 2*frag in source texels.
@fragment
fn fs_bloom_down(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let inv = vec2<f32>(1.0) / vec2<f32>(textureDimensions(bloom_src));
    let c = frag.xy * 2.0;
    let o = bloom.down_offset;
    var sum = bloom_tap(c, inv) * 4.0;
    sum += bloom_tap(c + vec2<f32>(-o, -o), inv);
    sum += bloom_tap(c + vec2<f32>(o, -o), inv);
    sum += bloom_tap(c + vec2<f32>(-o, o), inv);
    sum += bloom_tap(c + vec2<f32>(o, o), inv);
    return vec4<f32>(sum / 8.0, 1.0);
}

// Dual-filter upsample: dest texel centre = frag / 2 in source texels.
@fragment
fn fs_bloom_up(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let inv = vec2<f32>(1.0) / vec2<f32>(textureDimensions(bloom_src));
    let c = frag.xy * 0.5;
    let u = bloom.up_offset;
    var sum = bloom_tap(c + vec2<f32>(-2.0 * u, 0.0), inv);
    sum += bloom_tap(c + vec2<f32>(2.0 * u, 0.0), inv);
    sum += bloom_tap(c + vec2<f32>(0.0, -2.0 * u), inv);
    sum += bloom_tap(c + vec2<f32>(0.0, 2.0 * u), inv);
    sum += 2.0 * bloom_tap(c + vec2<f32>(-u, -u), inv);
    sum += 2.0 * bloom_tap(c + vec2<f32>(u, -u), inv);
    sum += 2.0 * bloom_tap(c + vec2<f32>(-u, u), inv);
    sum += 2.0 * bloom_tap(c + vec2<f32>(u, u), inv);
    return vec4<f32>(sum / 12.0, 1.0);
}
