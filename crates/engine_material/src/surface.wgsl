// Surface shader inputs are local to one sprite frame or tile. The host renders into
// this frame's atlas rectangle, before palette-independent lighting and scene compositing.
struct Effect {
    color: vec4<f32>,
    values: vec4<f32>,
    rect: vec4<f32>, // atlas xy and frame size (native texels)
    extra: array<vec4<f32>, 32>, // extra[0].x is palette row or -1; .y is blend operation
}
@group(0) @binding(0) var input_color: texture_2d<f32>;
@group(0) @binding(1) var<uniform> effect: Effect;
@group(0) @binding(2) var source_palette: texture_2d<f32>;
struct MaterialVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) source_uv: vec2<f32>,
}
fn source_pixel(pixel: vec2<i32>) -> vec4<f32> {
    let hi = vec2<i32>(effect.rect.zw) - vec2<i32>(1);
    let point = vec2<i32>(effect.rect.xy) + clamp(pixel, vec2<i32>(0), hi);
    let texel = textureLoad(input_color, point, 0);
    if effect.extra[0].x < 0.0 { return texel; }
    let slot = vec2<i32>(i32(round(texel.r * 255.0)), i32(effect.extra[0].x));
    let last = vec2<i32>(textureDimensions(source_palette)) - vec2<i32>(1);
    return textureLoad(source_palette, clamp(slot, vec2<i32>(0), last), 0);
}
