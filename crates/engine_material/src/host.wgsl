struct Effect {
    color: vec4<f32>,
    values: vec4<f32>,
    rect: vec4<f32>,
    unused_contacts: array<vec4<f32>, 32>,
}
@group(0) @binding(0) var input_color: texture_2d<f32>;
@group(0) @binding(1) var<uniform> effect: Effect;
struct MaterialVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) source_uv: vec2<f32>,
}
fn source_pixel(pixel: vec2<i32>) -> vec4<f32> {
    let lo = vec2<i32>(effect.rect.xy);
    return textureLoad(input_color, clamp(pixel, lo, lo + vec2<i32>(effect.rect.zw) - vec2<i32>(1)), 0);
}
