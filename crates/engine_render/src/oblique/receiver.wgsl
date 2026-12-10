// Only compiled into the World2d depth-tested sprite pipelines on oblique frames.
struct ObliqueSample { @location(0) color: vec4<f32>, @builtin(frag_depth) depth:f32, };

fn oblique_sprite(p:LitVertex, raw:vec4<f32>) -> ObliqueSample {
    var color = raw*p.color;
    if color.a <= 0.0 { discard; }
    if rig.oblique.z > 0.5 { color = shade_world(p,raw); }
    if p.metadata.y == 0u { return ObliqueSample(color,0.0); }
    // Unlike lighting's art-texel evaluation, compare depth at this raster sample,
    // including HD density and zoom. Both pipelines use the same oblique matrix rows.
    let plane = (rig.grid.xy + p.pos.xy)/(rig.grid.z*rig.grid.w);
    let mat = p.metadata.x;
    let surface = word(mat);
    let geom = word(mat+1u);
    var h = select(max(0.0,p.foot_scale.y-plane.y),surface.w,p.metadata.y==1u);
    if geom.x > 0.0 && p.metadata.y >= 3u {
        var inside = false;
        if geom.y >= 0.0 {
            let size = vec2<i32>(textureDimensions(receiver_mask));
            let tc = clamp(vec2<i32>(floor(p.uv*vec2<f32>(size))),vec2<i32>(0),size-1);
            inside = textureLoad(receiver_mask,tc,0).r > 127.0/255.0;
        }
        let local = (plane-p.foot_scale.xy)/p.foot_scale.zw;
        let hit = reconstruct(mat,vec3<f32>(local,0),u32(geom.x),geom.y,inside);
        if hit.index >= 0 { h = hit.h*p.foot_scale.w; }
    }
    return ObliqueSample(color,clamp((plane.y+2.0*h)*rig.oblique.x+rig.oblique.y,0.0,1.0));
}
@fragment fn fs_oblique_card(p:LitVertex) -> ObliqueSample {
    return oblique_sprite(p, textureSample(sprite_texture,sprite_sampler,p.uv));
}
fn oblique_palette(p:LitVertex) -> ObliqueSample {
    let index = textureSample(sprite_texture,sprite_sampler,p.uv).r;
    let size = vec2<i32>(textureDimensions(palette_texture));
    let slot=clamp(i32(round(index*255.0)),0,size.x-1);
    let row=clamp(i32(p.row),0,size.y-1);
    return oblique_sprite(p,textureLoad(palette_texture,vec2<i32>(slot,row),0));
}

@fragment fn fs_oblique_palette(p:LitVertex) -> ObliqueSample { return oblique_palette(p); }

struct GradedOblique {
    @location(0) color: vec4<f32>,
    @location(1) share: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};
fn graded_oblique(s: ObliqueSample) -> GradedOblique {
    return GradedOblique(s.color, graded_sprite(s.color).share, s.depth);
}
@fragment fn fs_graded_oblique_card(p: LitVertex) -> GradedOblique {
    return graded_oblique(oblique_sprite(p, textureSample(sprite_texture,sprite_sampler,p.uv)));
}
@fragment fn fs_graded_oblique_palette(p: LitVertex) -> GradedOblique {
    return graded_oblique(oblique_palette(p));
}
