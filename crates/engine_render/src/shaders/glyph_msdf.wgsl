// The outline atlas encodes signed distance in RGB, with an eight-texel full range.
// The owning page selects linear sampling. Derivatives reconstruct the screen-pixel range.
@fragment
fn fs_msdf(in: VertexOutput) -> @location(0) vec4<f32> {
    let field = textureSample(sprite_texture, sprite_sampler, in.uv).rgb;
    let median = max(min(field.r, field.g), min(max(field.r, field.g), field.b));
    let dims = vec2<f32>(textureDimensions(sprite_texture));
    let screen_range = max(dot(vec2<f32>(8.0) / dims, 1.0 / max(fwidth(in.uv), vec2<f32>(0.0000001))) * 0.5, 1.0);
    let coverage = clamp((median - 0.5) * screen_range + 0.5, 0.0, 1.0);
    let alpha = in.tint.a * coverage;
    if (alpha <= 0.0) { discard; }
    return vec4<f32>(in.tint.rgb, alpha);
}
