// A rebased, bounded age per instance avoids global-time precision loss in long sessions.
struct Camera { view_proj: mat4x4<f32>, };
@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var sprite_texture: texture_2d<f32>;
@group(1) @binding(1) var sprite_sampler: sampler;

struct Particle {
    @location(0) origin_age: vec4<f32>,
    @location(1) motion: vec4<f32>,
    @location(2) sizes_ab: vec4<f32>,
    @location(3) size_c: vec2<f32>,
    @location(4) uv: vec4<f32>,
    @location(5) color_a: vec4<f32>,
    @location(6) color_b: vec4<f32>,
    @location(7) color_c: vec4<f32>,
};
struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) tint: vec4<f32>,
};
@vertex
fn vs_main(@builtin(vertex_index) id: u32, p: Particle) -> Vertex {
    let corner = vec2<f32>(f32(id & 1u), f32((id >> 1u) & 1u));
    let seconds = p.origin_age.z;
    let phase = clamp(2.0 * p.origin_age.w, 0.0, 2.0);
    let first = min(phase, 1.0);
    let second = max(phase - 1.0, 0.0);
    let size = mix(mix(p.sizes_ab.xy, p.sizes_ab.zw, first), p.size_c, second);
    let center = p.origin_age.xy + seconds * (p.motion.xy + 0.5 * seconds * p.motion.zw);
    var out: Vertex;
    out.position = camera.view_proj * vec4<f32>(center + (corner-0.5) * size, 0.0, 1.0);
    out.uv = mix(p.uv.xy,p.uv.zw,corner);
    out.tint = mix(mix(p.color_a, p.color_b, first), p.color_c, second);
    return out;
}
@fragment
fn fs_main(v: Vertex) -> @location(0) vec4<f32> {
    return textureSample(sprite_texture,sprite_sampler,v.uv) * v.tint;
}

// The particle itself is unlit. Ordinary alpha blending removes the lamp
// share of covered sprites, and additive particles preserve the underlying share.
struct GradedParticle {
    @location(0) color:vec4<f32>,
    @location(1) share:vec4<f32>,
}
@fragment fn fs_graded(v:Vertex) -> GradedParticle {
    let color = textureSample(sprite_texture, sprite_sampler, v.uv) * v.tint;
    return GradedParticle(color, vec4<f32>(0.0, 0.0, 0.0, color.a));
}
