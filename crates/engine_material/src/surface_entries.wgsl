@vertex
fn vs_fullscreen(@builtin(vertex_index) index: u32) -> MaterialVertex {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var vertex: MaterialVertex;
    vertex.position = vec4<f32>(uv.x*2.0-1.0, 1.0-uv.y*2.0, 0.0, 1.0);
    vertex.source_uv = material_vertex(uv);
    return vertex;
}
@fragment
fn fs_material(in: MaterialVertex) -> @location(0) vec4<f32> {
    let p = vec2<i32>(floor(in.source_uv * effect.rect.zw));
    let base = source_pixel(p);
    let color = clamp(material_fragment(p, in.source_uv, base), vec4<f32>(0.0), vec4<f32>(1.0));
    let blend = i32(effect.extra[0].y);
    if blend == 0 { return color; }
    let alpha = color.a + base.a * (1.0 - color.a);
    if alpha == 0.0 { return vec4<f32>(0.0); }
    if blend == 2 { return vec4<f32>(min(base.rgb + color.rgb*color.a, vec3<f32>(1.0)), alpha); }
    return vec4<f32>((color.rgb*color.a + base.rgb*base.a*(1.0-color.a)) / alpha, alpha);
}
