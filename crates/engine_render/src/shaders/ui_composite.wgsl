// Ui phase: composites the retained-UI canvas (UiTarget) over the output at its own integer
// UI scale, crisp-nearest, with premultiplied alpha and sRGB-aware output (ADR-0004).
//
// The UI canvas is drawn with straight-alpha blending over transparent black, which leaves
// premultiplied colours in it. Every output pixel picks exactly one canvas texel with integer
// maths (textureLoad), so each UI pixel becomes an exact S x S block. Opaque texels are written
// bit-exact on non-sRGB outputs; sRGB outputs are pre-linearised like the scene composite.

struct UiCompositeUniform {
    surface_size: vec2<f32>,
    ui_size: vec2<i32>,
    scale: i32,
    srgb_output: u32,
    _pad: vec2<u32>,
};

@group(0) @binding(0) var<uniform> params: UiCompositeUniform;
@group(0) @binding(1) var ui_canvas: texture_2d<f32>;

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
    let ui = p / max(params.scale, 1);
    if (any(ui < vec2<i32>(0)) || any(ui >= params.ui_size)) {
        discard;
    }
    // The canvas keeps the SceneTarget's 1-texel margin on every edge.
    var color = textureLoad(ui_canvas, ui + vec2<i32>(1), 0);
    if (color.a <= 0.0) {
        discard;
    }
    if (params.srgb_output != 0u) {
        let straight = color.rgb / color.a;
        color = vec4<f32>(srgb_to_linear(straight) * color.a, color.a);
    }
    // Premultiplied: the pipeline blends with (One, OneMinusSrcAlpha).
    return color;
}
