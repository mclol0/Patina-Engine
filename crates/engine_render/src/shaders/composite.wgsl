// CompositeUpscale: integer nearest upscale of the SceneTarget to the surface with the
// sub-pixel camera shift, letterbox bars and sRGB-aware output (ADR-0002 sections 2 and 3).
//
// Every physical pixel picks exactly one scene texel with integer maths (textureLoad), so each
// texel becomes an exact S x S block on every backend. Pixel coordinates come from a varying
// derived from clip space (not @builtin(position)) so they are top-left based on every backend.

struct CompositeUniform {
    surface_size: vec2<f32>,
    _pad0: vec2<f32>,
    dst_origin: vec2<i32>,
    dst_size: vec2<i32>,
    shift: vec2<i32>,
    scale: i32,
    srgb_output: u32,
    bar_color: vec4<f32>,
};

@group(0) @binding(0) var<uniform> params: CompositeUniform;
@group(0) @binding(1) var scene: texture_2d<f32>;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) pixel: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> VertexOutput {
    // Fullscreen triangle: uv (0,0), (2,0), (0,2).
    let uv = vec2<f32>(f32((vertex_index << 1u) & 2u), f32(vertex_index & 2u));
    var out: VertexOutput;
    out.clip_position = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.pixel = uv * params.surface_size;
    return out;
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let p = vec2<i32>(floor(in.pixel));
    let d = p - params.dst_origin;
    var color = params.bar_color;
    if (all(d >= vec2<i32>(0)) && all(d < params.dst_size)) {
        let size = vec2<i32>(textureDimensions(scene));
        let texel = clamp(
            (d + params.shift) / params.scale + vec2<i32>(1),
            vec2<i32>(0),
            size - vec2<i32>(1),
        );
        color = textureLoad(scene, texel, 0);
    }
    if (params.srgb_output != 0u) {
        // The hardware re-encodes linear -> sRGB on write, giving back the exact source bytes.
        color = vec4<f32>(srgb_to_linear(color.rgb), color.a);
    }
    return vec4<f32>(color.rgb, 1.0);
}
