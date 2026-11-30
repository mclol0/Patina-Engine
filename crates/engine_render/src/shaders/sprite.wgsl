// Instanced sprite quads into the low-resolution SceneTarget (WebGL2-safe: uniforms and
// per-instance vertex attributes only, no storage buffers).

struct CameraUniform {
    // World pixels (+Y down) -> SceneTarget clip space, camera snapped to whole texels.
    view_proj: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> camera: CameraUniform;
@group(1) @binding(0) var sprite_texture: texture_2d<f32>;
@group(1) @binding(1) var sprite_sampler: sampler;

struct InstanceInput {
    @location(0) origin: vec2<f32>,
    @location(1) axis_x: vec2<f32>,
    @location(2) axis_y: vec2<f32>,
    @location(3) depth: vec2<f32>,
    @location(4) uv_rect: vec4<f32>,
    @location(5) tint: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) tint: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32, instance: InstanceInput) -> VertexOutput {
    // Triangle strip corners: 0 = (0,0), 1 = (1,0), 2 = (0,1), 3 = (1,1).
    let corner = vec2<f32>(f32(vertex_index & 1u), f32((vertex_index >> 1u) & 1u));
    let world = instance.origin + instance.axis_x * corner.x + instance.axis_y * corner.y;
    var out: VertexOutput;
    out.clip_position = camera.view_proj * vec4<f32>(world, instance.depth.x, 1.0);
    out.uv = mix(instance.uv_rect.xy, instance.uv_rect.zw, corner);
    out.tint = instance.tint;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let color = textureSample(sprite_texture, sprite_sampler, in.uv) * in.tint;
    if (color.a <= 0.0) {
        discard;
    }
    // Straight alpha: the pipeline blends with (SrcAlpha, OneMinusSrcAlpha).
    return color;
}
