// Drawn INSIDE world_2d_pass between receiver and caster batches. The mask is not an
// attachment of that pass (no feedback loop). Straight-alpha blend over the ground.
struct ShadowResolveUniform {
    color_opacity: vec4<f32>, // rgb = raw sRGB bytes / 255, a = opacity
};
@group(0) @binding(0) var<uniform> shadow_resolve: ShadowResolveUniform;
@group(0) @binding(1) var shadow_mask: texture_2d<f32>;

@fragment
fn fs_shadow_resolve(in: FullscreenOut) -> @location(0) vec4<f32> {
    let m = textureLoad(shadow_mask, vec2<i32>(floor(in.clip_position.xy)), 0).r;
    if (m <= 0.0) {
        discard;
    }
    return vec4<f32>(shadow_resolve.color_opacity.rgb, shadow_resolve.color_opacity.a * m);
}
