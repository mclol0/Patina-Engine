// The same Absolute irradiance and byte transfer used for sprites. Each mesh has
// its own bounded list of intersecting local lights. Meshes all use reserved id 0xffff.
fn mesh_visibility(info: vec4<f32>, map: texture_2d<f32>, p: vec3<f32>) -> f32 {
    let coord = vec2<i32>(floor(p.xy+p.z*info.zw)-info.xy);
    if any(coord<vec2(0)) || any(coord>=vec2<i32>(textureDimensions(map))) { return 1.0; }
    let packed = vec2<u32>(round(textureLoad(map, coord, 0).rg*255.0));
    let h = f32(packed.r+256u*packed.g)/16.0;
    return select(1.0,0.0,h>p.z+rig.lights.z);
}
fn lit_mesh(v: MeshVertex) -> vec4<f32> {
    let albedo = mesh_cutout(v);
    let material = word(u32(rig.oblique.w)+v.mesh_index);
    let p = v.xyh;
    let ao_coord=vec2<i32>(floor(p.xy*rig.grid.z*rig.grid.w)-rig.grid.xy);
    let ao=all(ao_coord>=vec2<i32>(0)) && all(ao_coord<vec2<i32>(textureDimensions(contacts)))
        && textureLoad(contacts,ao_coord,0).r>0.5;
    var vis = vec2(1.0);
    if rig.lights.w >= 1.0 { vis.x = mesh_visibility(rig.map0,occlusion0,p); }
    if rig.lights.w >= 2.0 { vis.y = mesh_visibility(rig.map1,occlusion1,p); }
    let rgb = shade_surface(albedo.rgb,v.normal,p,material.z,0.0,vis,ao,0.0,
        vec3(-1.0),u32(material.x),u32(material.y),false);
    return vec4(rgb,1.0);
}
@fragment fn fs_lit_mesh(v: MeshVertex) -> @location(0) vec4<f32> { return lit_mesh(v); }
@fragment fn fs_graded_mesh(v: MeshVertex) -> GradedSprite { return graded_sprite(lit_mesh(v)); }
