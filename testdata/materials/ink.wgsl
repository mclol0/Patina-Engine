fn material_vertex(uv: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(mix(uv.x, 1.0-uv.x, param_mirror()), uv.y);
}
fn material_fragment(pixel: vec2<i32>, uv: vec2<f32>, base: vec4<f32>) -> vec4<f32> {
    let color = param_color();
    return vec4<f32>(base.rgb * color.rgb, base.a * color.a);
}
