// World2d shadow mask. Target: R8Unorm, blend Max(One, One), no depth.
// Shadow instances reuse SpriteInstance: tint.x = alpha cutoff, tested on the texel's own alpha
// (the CPU's opaque bounds use the same rule, so the mask never depends on the sprite tint).
// Every covered texel writes 1.0, so overlapping casters never accumulate.

@fragment
fn fs_shadow(in: VertexOutput) -> @location(0) vec4<f32> {
    let a = textureSample(sprite_texture, sprite_sampler, in.uv).a;
    if (a <= in.tint.x) {
        discard;
    }
    return vec4<f32>(1.0, 0.0, 0.0, 1.0);
}

@fragment
fn fs_shadow_palette(in: VertexOutput) -> @location(0) vec4<f32> {
    // Same slot/row lookup as fs_palette; only the palette alpha matters.
    let index = textureSample(sprite_texture, sprite_sampler, in.uv).r;
    let size = vec2<i32>(textureDimensions(palette_texture));
    let slot = clamp(i32(round(index * 255.0)), 0, size.x - 1);
    let row = clamp(i32(round(in.palette_row)), 0, size.y - 1);
    let a = textureLoad(palette_texture, vec2<i32>(slot, row), 0).a;
    if (a <= in.tint.x) {
        discard;
    }
    return vec4<f32>(1.0, 0.0, 0.0, 1.0);
}

@fragment
fn fs_shadow_contact(in: VertexOutput) -> @location(0) vec4<f32> {
    // Contacts arrive as one 1-texel-tall instance per ellipse row whose span the CPU took from
    // Pillow's ellipse fill (shadow.rs pillow_ellipse_rows), so every rasterised texel is inside.
    return vec4<f32>(1.0, 0.0, 0.0, 1.0);
}
