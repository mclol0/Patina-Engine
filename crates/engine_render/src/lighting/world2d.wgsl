// Frame and material tables shared by the plain and indexed sprite pipelines.
struct Rig {
    sky:vec4<f32>, bounce:vec4<f32>, ref_sky:vec4<f32>, ref_bounce:vec4<f32>,
    ref_sun:vec4<f32>, ref_ci:vec4<f32>, params:vec4<f32>, ao:vec4<f32>, lights:vec4<f32>,
    grid:vec4<f32>, map0:vec4<f32>, map1:vec4<f32>, oblique:vec4<f32>, srgb:array<vec4<f32>,256>,
}
@group(2) @binding(0) var<uniform> rig:Rig;
@group(2) @binding(1) var material_table:texture_2d<f32>;
@group(2) @binding(2) var occlusion0:texture_2d<f32>;
@group(2) @binding(3) var occlusion1:texture_2d<f32>;
@group(2) @binding(4) var contacts:texture_2d<f32>;
@group(3) @binding(0) var receiver_mask:texture_2d<f32>;

fn word(i:u32)->vec4<f32> {
    let width=textureDimensions(material_table).x;
    return textureLoad(material_table,vec2<i32>(vec2<u32>(i%width,i/width)),0);
}

struct LitVertex {
    @builtin(position) pos:vec4<f32>, @location(0) uv:vec2<f32>,
    @location(1) @interpolate(flat) color:vec4<f32>, @location(2) @interpolate(flat) row:f32,
    @location(3) @interpolate(flat) foot_scale:vec4<f32>, @location(4) @interpolate(flat) metadata:vec4<u32>,
    @location(5) @interpolate(flat) origin:vec2<f32>, @location(6) @interpolate(flat) axes:vec4<f32>,
    @location(7) @interpolate(flat) frame:vec4<f32>,
}

@vertex
fn vs_lit(@builtin(vertex_index) ix:u32, sprite:InstanceInput, @location(6) foot_scale:vec4<f32>, @location(7) metadata:vec4<u32>)->LitVertex {
    let corner=vec2<f32>(f32(ix&1u),f32(ix>>1u));
    let world=sprite.origin+sprite.axis_x*corner.x+sprite.axis_y*corner.y;
    return LitVertex(camera.view_proj*vec4<f32>(world,sprite.depth.x,1.0),
        mix(sprite.uv_rect.xy,sprite.uv_rect.zw,corner),sprite.tint,sprite.depth.y,foot_scale,metadata,sprite.origin,vec4(sprite.axis_x,sprite.axis_y),sprite.uv_rect);
}
struct Part {
    a:vec4<f32>, b:vec4<f32>, roof:vec4<f32>,
}
fn material_part(mat:u32,i:u32)->Part {
    let addr=mat+5u+3u*i;
    return Part(word(addr),word(addr+1u),word(addr+2u));
}
struct Hit {
    h:f32, index:i32,
}
fn reconstruct(mat:u32, o:vec3<f32>, count:u32, mask_group:f32, inside:bool)->Hit {
    var preferred=Hit(-1.0,-1);
    var fallback=Hit(-1.0,-1);
    for (var i=0u;i<count;i++) {
        let p=material_part(mat,i);
        let t=shape_interval(o,vec3<f32>(0,1,1),p.a,p.b,p.roof);
        if t.y<max(t.x,0.0) {continue;}
        let matches=p.b.w==mask_group;
        if mask_group<0.0 || inside || !matches {
            if t.y>fallback.h {fallback=Hit(t.y,i32(i));}
        }
        if inside && matches && t.y>preferred.h {preferred=Hit(t.y,i32(i));}
    }
    if preferred.index>=0 {return preferred;}
    return fallback;
}
fn face_normal(p:Part,o:vec3<f32>,t:f32)->vec3<f32> {
    let dir=vec3<f32>(0,1,1);
    let point=o+dir*t;
    switch u32(p.a.w) {
        case 0u, 1u: {
            // Camera ray is always parallel to the X faces, and travels in +Y,+H.
            // Test the upper Y face first; it precedes roof/top in the CPU mirror.
            if p.b.y-o.y==t {return vec3<f32>(0,1,0);}
            if p.a.w==0.0 {return vec3<f32>(0,0,1);}
            let axis=select(vec3<f32>(1,0,0),vec3<f32>(0,1,0),p.roof.w==1.0);
            let slope=p.roof.x*axis;
            let n1=slope+vec3<f32>(0,0,1);
            let n2=-slope+vec3<f32>(0,0,1);
            if dot(n1,dir)>0.0 && (p.roof.y-dot(n1,o))/dot(n1,dir)==t {return normalize(n1);}
            return normalize(n2);
        }
        case 3u: {return normalize((point-p.a.xyz)/(p.b.xyz*p.b.xyz));}
        case 4u: {
            let neck=p.b.z-p.b.x;
            if point.z>=neck {return normalize(point-vec3<f32>(p.a.xy,neck));}
            return normalize(vec3<f32>(point.xy-p.a.xy,0));
        }
        default: {
            let radial=(point.xy-p.a.xy)/(p.b.xy*p.b.xy);
            if point.z>=p.b.z && dot((point.xy-p.a.xy)/p.b.xy,(point.xy-p.a.xy)/p.b.xy)<1.0 {return vec3<f32>(0,0,1);}
            return normalize(vec3<f32>(radial,0));
        }
    }
}
fn visible(p:LitVertex,info:vec4<f32>,map:texture_2d<f32>,pos:vec3<f32>,hit:Hit,count:u32)->f32 {
    let q=floor(pos.xy+pos.z*info.zw);
    let texel=vec2<i32>(q-info.xy);
    if any(texel<vec2<i32>(0)) || any(texel>=vec2<i32>(textureDimensions(map))) {return 1.0;}
    let bytes=vec4<u32>(round(textureLoad(map,texel,0)*255.0));
    let z=f32(bytes.r+256u*bytes.g)/16.0;
    // A group exit can only raise the threshold. Avoid reconstructing exit
    // rays for clear map texels and every receiver already above the stored height.
    if z <= pos.z + rig.lights.z { return 1.0; }
    let id=bytes.b+256u*bytes.a;
    var threshold=pos.z;
    if hit.index>=0 {
        let group=material_part(p.metadata.x,u32(hit.index)).b.w;
        let scale=p.foot_scale.zw;
        let o=vec3<f32>((q+vec2<f32>(0.5)-p.foot_scale.xy)/scale,0);
        let d=vec3<f32>(-info.z*scale.y/scale.x,-info.w,1);
        for(var i=0u;i<count;i++) {
            let part=material_part(p.metadata.x,i);
            if part.b.w!=group {continue;}
            let t=shape_interval(o,d,part.a,part.b,part.roof);
            if t.y>=max(t.x,0.0) {threshold=max(threshold,t.y*scale.y);}
        }
    } else if p.metadata.y!=1u && id==p.metadata.z {return 1.0;}
    return select(1.0,0.0,z>threshold+rig.lights.z);
}
fn shade_world(p:LitVertex,raw:vec4<f32>)->vec4<f32> {
    let color=raw*p.color;
    if color.a<=0.0 {discard;}
    if p.metadata.y==0u {return color;}
    let size = vec2<f32>(textureDimensions(sprite_texture));
    let texel = floor(p.uv * size);
    let ground = p.metadata.y == 1u;
    // Ground tiles use the continuous art grid. On a sprite, reconstruct at the
    // *sampled source texel's* centre, including fractional HD scale, flipped
    // atlas frames, and the same snapped transform used by the rasterizer.
    var world = (floor((rig.grid.xy+floor(p.pos.xy))/rig.grid.z)+vec2<f32>(0.5))/rig.grid.w;
    if !ground {
        let frame = round(p.frame * size.xyxy);
        let center = texel + vec2<f32>(0.5) - frame.xy;
        let span = frame.zw - frame.xy;
        world = p.origin + (p.axes.xy/span.x)*center.x + (p.axes.zw/span.y)*center.y;
    }
    let local=(world-p.foot_scale.xy)/p.foot_scale.zw;
    let mat=p.metadata.x;
    let surface=word(mat);
    let geom=word(mat+1u);
    let emission=word(mat+2u);
    let addresses=word(mat+3u);
    let emission_frame=word(mat+4u);
    var hit=Hit(-1.0,-1);
    var normal=select(vec3<f32>(0,0.6,0.8),vec3<f32>(0,0,1),ground);
    let count=u32(geom.x);
    if count>0u && p.metadata.y>=3u {
        var inside=false;
        if geom.y>=0.0 {
            let sz=vec2<i32>(textureDimensions(receiver_mask));
            let tc=clamp(vec2<i32>(floor(p.uv*vec2<f32>(sz))),vec2<i32>(0),sz-1);
            inside=textureLoad(receiver_mask,tc,0).r>127.0/255.0;
        }
        let o=vec3<f32>(local,0);
        hit=reconstruct(mat,o,count,geom.y,inside);
        if hit.index>=0 && surface.y>0.0 {
            let n=face_normal(material_part(mat,u32(hit.index)),o,hit.h);
            let world_n=normalize(n/vec3<f32>(p.foot_scale.z,p.foot_scale.w,p.foot_scale.w));
            normal=normalize(normal*(1.0-surface.y)+world_n*surface.y);
        }
    }
    var h=select(max(0.0,p.foot_scale.y-world.y),surface.w,ground);
    if hit.index>=0 {h=hit.h*p.foot_scale.w;}
    let pos=vec3<f32>(world.x,world.y+h,h);
    var vis = vec2<f32>(1.0);
    if rig.lights.w >= 1.0 { vis.x = visible(p,rig.map0,occlusion0,pos,hit,count); }
    if rig.lights.w >= 2.0 { vis.y = visible(p,rig.map1,occlusion1,pos,hit,count); }
    let ao_coord=vec2<i32>(floor(pos.xy*rig.grid.z*rig.grid.w)-rig.grid.xy);
    let ao=all(ao_coord>=vec2<i32>(0)) && all(ao_coord<vec2<i32>(textureDimensions(contacts))) && textureLoad(contacts,ao_coord,0).r>0.5;
    var e=0.0;
    let coord=(texel-emission_frame.xy)*emission_frame.z;
    for(var i=0u;i<u32(geom.z);i++) {
        let rect=word(u32(addresses.x)+i);
        if all(coord>=rect.xy) && all(coord<rect.zw) {e=geom.w;break;}
    }
    return vec4<f32>(shade_surface(color.rgb,normal,pos,surface.x,surface.z,vis,ao,e,emission.xyz,u32(addresses.y),u32(addresses.z),p.metadata.y!=4u),color.a);
}
@fragment
fn fs_lit(p:LitVertex)->@location(0) vec4<f32> {
    return shade_world(p,textureSample(sprite_texture,sprite_sampler,p.uv));
}
fn lit_palette(p:LitVertex)->vec4<f32> {
    let index=textureSample(sprite_texture,sprite_sampler,p.uv).r;
    let size=vec2<i32>(textureDimensions(palette_texture));
    let slot=clamp(i32(round(index*255.0)),0,size.x-1);
    let row=clamp(i32(p.row),0,size.y-1);
    return shade_world(p,textureLoad(palette_texture,vec2<i32>(slot,row),0));
}

@fragment fn fs_lit_palette(p:LitVertex) -> @location(0) vec4<f32> {
    return lit_palette(p);
}

struct GradedSprite {
    @location(0) color: vec4<f32>,
    @location(1) share: vec4<f32>,
}
fn graded_sprite(color: vec4<f32>) -> GradedSprite {
    return GradedSprite(color, vec4<f32>(lamp_share, 0.0, 0.0, color.a));
}
@fragment fn fs_graded_sprite(p: LitVertex) -> GradedSprite {
    return graded_sprite(shade_world(p, textureSample(sprite_texture, sprite_sampler, p.uv)));
}
@fragment fn fs_graded_palette(p: LitVertex) -> GradedSprite {
    return graded_sprite(lit_palette(p));
}
