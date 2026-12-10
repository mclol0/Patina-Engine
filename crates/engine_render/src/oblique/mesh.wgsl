struct MeshVertex {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) tint: vec4<f32>,
    @location(2) @interpolate(flat) cutoff: f32,
    @location(3) xyh: vec3<f32>,
    @location(4) @interpolate(flat) normal: vec3<f32>,
    @location(5) @interpolate(flat) mesh_index: u32,
};
@vertex fn vs_mesh(@location(0) xyh: vec3<f32>, @location(1) uv: vec2<f32>,
    @location(2) tint: vec4<f32>, @location(3) cutoff: f32,
    @location(4) normal: vec3<f32>, @location(5) mesh_index: u32) -> MeshVertex {
    return MeshVertex(camera.view_proj * vec4<f32>(xyh,1.0), uv, tint, cutoff, xyh, normal, mesh_index);
}
fn mesh_cutout(v: MeshVertex) -> vec4<f32> {
    let rgba = textureSample(sprite_texture, sprite_sampler, v.uv) * v.tint;
    if rgba.a <= v.cutoff { discard; }
    return vec4<f32>(rgba.rgb, 1.0);
}
@fragment fn fs_mesh(v: MeshVertex) -> @location(0) vec4<f32> { return mesh_cutout(v); }

struct MeshCaster { @location(0) packed: vec4<f32>, @builtin(frag_depth) depth: f32, };
@fragment fn fs_mesh_caster(v: MeshVertex) -> MeshCaster {
    _ = mesh_cutout(v);
    let h = u32(clamp(floor(v.xyh.z * 16.0 + 0.5), 0.0, 65535.0));
    return MeshCaster(vec4<f32>(f32(h & 255u)/255.0, f32(h >> 8u)/255.0, 1.0, 1.0),
                      max(v.pos.z, 1.0/65535.0));
}
