// Instanced sprite quads into the low-resolution SceneTarget (WebGL2-safe: uniforms, textures
// and per-instance vertex attributes only, no storage buffers).
//
// Two fragment entry points share the vertex stage:
// - fs_main: plain straight-alpha RGBA sprites.
// - fs_palette: indexed sprites. The R8 index texture holds a palette slot per texel; the colour
//   (and the per-slot alpha) comes from the palette strip at (slot, row), where the row travels
//   in the instance data so different rows never split a batch.

struct CameraUniform {
    // World pixels (+Y down) -> SceneTarget clip space, camera snapped to whole texels.
    view_proj: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> camera: CameraUniform;
@group(1) @binding(0) var sprite_texture: texture_2d<f32>;
@group(1) @binding(1) var sprite_sampler: sampler;
// Palette pipeline only: one palette per row, `colors_per_row` slots wide.
@group(1) @binding(2) var palette_texture: texture_2d<f32>;

struct InstanceInput {
    @location(0) origin: vec2<f32>,
    @location(1) axis_x: vec2<f32>,
    @location(2) axis_y: vec2<f32>,
    // x: world z, y: palette row.
    @location(3) depth: vec2<f32>,
    @location(4) uv_rect: vec4<f32>,
    @location(5) tint: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) tint: vec4<f32>,
    // Constant across the quad; rounded in the fragment shader.
    @location(2) palette_row: f32,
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
    out.palette_row = instance.depth.y;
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

@fragment
fn fs_palette(in: VertexOutput) -> @location(0) vec4<f32> {
    // R8Unorm stores slot / 255 exactly; round back to the integer slot.
    let index = textureSample(sprite_texture, sprite_sampler, in.uv).r;
    let size = vec2<i32>(textureDimensions(palette_texture));
    let slot = clamp(i32(round(index * 255.0)), 0, size.x - 1);
    let row = clamp(i32(round(in.palette_row)), 0, size.y - 1);
    let color = textureLoad(palette_texture, vec2<i32>(slot, row), 0) * in.tint;
    if (color.a <= 0.0) {
        discard;
    }
    return color;
}

// Stencil-only sprite mask cutouts: alpha threshold travels in `in.tint.a` while the pipeline
// disables colour writes (`ColorWrites::empty()`) and writes the target channel bit to stencil.
@fragment
fn fs_mask(in: VertexOutput) -> @location(0) vec4<f32> {
    let alpha = textureSample(sprite_texture, sprite_sampler, in.uv).a;
    if (alpha <= in.tint.a) {
        discard;
    }
    return vec4<f32>(0.0);
}

@fragment
fn fs_mask_palette(in: VertexOutput) -> @location(0) vec4<f32> {
    let index = textureSample(sprite_texture, sprite_sampler, in.uv).r;
    let size = vec2<i32>(textureDimensions(palette_texture));
    let slot = clamp(i32(round(index * 255.0)), 0, size.x - 1);
    let row = clamp(i32(round(in.palette_row)), 0, size.y - 1);
    let alpha = textureLoad(palette_texture, vec2<i32>(slot, row), 0).a;
    if (alpha <= in.tint.a) {
        discard;
    }
    return vec4<f32>(0.0);
}
