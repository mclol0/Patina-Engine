// Analytic light-ray intervals in pivot-relative (X,Y,H). Heights and direction
// are in the authored proxy frame until the last conversion to world pixels.
struct ProxyInstance {
    @location(0) bounds: vec4<f32>,
    @location(1) foot_scale: vec4<f32>,
    @location(2) ray_bias: vec4<f32>,
    @location(3) a: vec4<f32>,
    @location(4) b: vec4<f32>,
    @location(5) roof: vec4<f32>,
    @location(6) source: vec4<f32>,
    @location(7) art: vec4<f32>,
};
struct ProxyVertex {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(flat) foot_scale: vec4<f32>,
    @location(1) @interpolate(flat) ray_bias: vec4<f32>,
    @location(2) @interpolate(flat) a: vec4<f32>,
    @location(3) @interpolate(flat) b: vec4<f32>,
    @location(4) @interpolate(flat) roof: vec4<f32>,
    @location(5) @interpolate(flat) source: vec4<f32>,
    @location(6) @interpolate(flat) art: vec4<f32>,
};
@vertex
fn vs_proxy(@builtin(vertex_index) idx: u32, p: ProxyInstance) -> ProxyVertex {
    let corner = vec2<f32>(f32(idx & 1u), f32(idx >> 1u));
    let world = mix(p.bounds.xy, p.bounds.zw, corner);
    return ProxyVertex(camera.view_proj * vec4<f32>(world, 0.0, 1.0),
        p.foot_scale, p.ray_bias, p.a, p.b, p.roof, p.source, p.art);
}

const MISS = vec2<f32>(1e30, -1e30);
const ALL_HEIGHTS = vec2<f32>(-1e30, 1e30);
fn intersect(a: vec2<f32>, b: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(max(a.x,b.x), min(a.y,b.y));
}
fn slab(o: f32, d: f32, lo: f32, hi: f32) -> vec2<f32> {
    if d == 0.0 {
        return select(MISS, ALL_HEIGHTS, o >= lo && o <= hi);
    }
    let entry = (lo-o)/d;
    let exit = (hi-o)/d;
    return vec2<f32>(min(entry,exit), max(entry,exit));
}
fn halfspace(o: f32, d: f32, c: f32) -> vec2<f32> {
    if d == 0.0 { return select(MISS,ALL_HEIGHTS,o <= c); }
    let t = (c-o)/d;
    return select(vec2<f32>(t,1e30), vec2<f32>(-1e30,t), d > 0.0);
}
fn quadratic(a: f32, b: f32, c: f32) -> vec2<f32> {
    let disc = b*b - 4.0*a*c;
    if disc < 0.0 { return MISS; }
    let s = sqrt(disc);
    return vec2<f32>(-b-s,-b+s)/(2.0*a);
}
fn ellipsoid(o: vec3<f32>, d: vec3<f32>, center: vec3<f32>, radii: vec3<f32>) -> vec2<f32> {
    let p = (o-center)/radii;
    let v = d/radii;
    return quadratic(dot(v,v),2.0*dot(p,v),dot(p,p)-1.0);
}
fn cylinder(o: vec3<f32>, d: vec3<f32>, center: vec2<f32>, radii: vec2<f32>, h: vec2<f32>) -> vec2<f32> {
    let p = (o.xy-center)/radii;
    let v = d.xy/radii;
    let a = dot(v,v);
    let c = dot(p,p)-1.0;
    let caps = slab(o.z,d.z,h.x,h.y);
    if a <= 1e-12 { return select(MISS, caps, c <= 0.0); }
    return intersect(caps, quadratic(a,2.0*dot(p,v),c));
}
fn shape_interval(o: vec3<f32>, d: vec3<f32>, a: vec4<f32>, b: vec4<f32>, roof: vec4<f32>) -> vec2<f32> {
    // 0 = box or carved silhouette, 1 = gable, 2 = cylinder, 3 = ellipsoid, 4 = capsule.
    switch u32(a.w) {
        case 0u, 1u: {
            var t = intersect(slab(o.x,d.x,a.x,b.x),slab(o.y,d.y,a.y,b.y));
            t = intersect(t,slab(o.z,d.z,a.z,b.z));
            if a.w == 1.0 {
                // Both roof plane coefficients are rounded on the CPU as in the mirror.
                let axis_o = select(o.x,o.y,roof.w == 1.0);
                let axis_d = select(d.x,d.y,roof.w == 1.0);
                t = intersect(t,halfspace(roof.x*axis_o+o.z,roof.x*axis_d+d.z,roof.y));
                t = intersect(t,halfspace(-roof.x*axis_o+o.z,-roof.x*axis_d+d.z,roof.z));
            }
            return t;
        }
        case 2u: { return cylinder(o,d,a.xy,b.xy,vec2<f32>(a.z,b.z)); }
        case 3u: { return ellipsoid(o,d,a.xyz,b.xyz); }
        default: {
            let neck = b.z - b.x;
            let cap = intersect(ellipsoid(o,d,vec3<f32>(a.xy,neck),vec3<f32>(b.x)),
                                halfspace(-o.z,-d.z,-max(neck,a.z)));
            if neck <= a.z { return cap; }
            let body = cylinder(o,d,a.xy,b.xx,vec2<f32>(a.z,neck));
            if cap.x > cap.y { return body; }
            if body.x > body.y { return cap; }
            return vec2<f32>(min(cap.x, body.x), max(cap.y, body.y));
        }
    }
}
fn proxy_ray_origin(p: ProxyVertex) -> vec3<f32> {
    let target_texel = shadow_grid.target_origin + vec2<i32>(floor(p.pos.xy));
    let d = shadow_grid.density;
    let art = vec2<i32>(shadow_div_euclid_1(target_texel.x,d), shadow_div_euclid_1(target_texel.y,d));
    let world = (vec2<f32>(art) + vec2<f32>(0.5))/shadow_grid.art_zoom;
    return vec3<f32>((world-p.foot_scale.xy)/p.foot_scale.zw,0.0);
}
fn chord_texel(p: ProxyVertex, point: vec3<f32>) -> vec2<i32> {
    let local = vec2<f32>(point.x,point.y-point.z);
    return vec2<i32>(floor(p.art.xy + local/p.art.z));
}
fn covers_frame(texel: vec2<i32>, p: ProxyVertex) -> bool {
    return all(texel >= vec2<i32>(0)) && all(texel < vec2<i32>(p.source.zw));
}
fn proxy_chord(p: ProxyVertex, o: vec3<f32>, d: vec3<f32>) -> vec2<f32> {
    let t = shape_interval(o,d,p.a,p.b,p.roof);
    return vec2<f32>(max(t.x,0.0),t.y);
}
fn chord_sample(t: vec2<f32>, i: i32) -> f32 {
    return t.x + (t.y-t.x)*((f32(i)+0.5)/8.0);
}
fn height_rgba(p: ProxyVertex, o: vec3<f32>, d: vec3<f32>, t: vec2<f32>) -> f32 {
    if t.y < t.x { return -1.0; }
    if p.ray_bias.w < 0.0 { return t.y; }
    for (var i = 7; i >= 0; i--) {
        let h = chord_sample(t,i);
        let texel = chord_texel(p,o+h*d);
        if covers_frame(texel,p) {
            let alpha = textureLoad(sprite_texture,vec2<i32>(p.source.xy)+texel,0).a;
            if alpha > p.ray_bias.w { return h; }
        }
    }
    return -1.0;
}
fn height_palette(p: ProxyVertex, o: vec3<f32>, d: vec3<f32>, t: vec2<f32>) -> f32 {
    if t.y < t.x { return -1.0; }
    if p.ray_bias.w < 0.0 { return t.y; }
    let size = vec2<i32>(textureDimensions(palette_texture));
    let row = clamp(i32(p.art.w),0,size.y-1);
    for (var i = 7; i >= 0; i--) {
        let h = chord_sample(t,i);
        let texel = chord_texel(p,o+h*d);
        if covers_frame(texel,p) {
            let slot = textureLoad(sprite_texture,vec2<i32>(p.source.xy)+texel,0).r;
            let x = min(i32(round(slot*255.0)),size.x-1);
            if textureLoad(palette_texture,vec2<i32>(x,row),0).a > p.ray_bias.w { return h; }
        }
    }
    return -1.0;
}
@fragment
fn fs_proxy_mask(p: ProxyVertex) -> @location(0) vec4<f32> {
    let o = proxy_ray_origin(p);
    let d = vec3<f32>(p.ray_bias.xy,1.0);
    if height_rgba(p,o,d,proxy_chord(p,o,d))*p.foot_scale.w <= p.ray_bias.z { discard; }
    return vec4<f32>(1.0);
}
@fragment
fn fs_proxy_palette(p: ProxyVertex) -> @location(0) vec4<f32> {
    let o = proxy_ray_origin(p);
    let d = vec3<f32>(p.ray_bias.xy,1.0);
    if height_palette(p,o,d,proxy_chord(p,o,d))*p.foot_scale.w <= p.ray_bias.z { discard; }
    return vec4<f32>(1.0);
}

struct MapFragment {
    @location(0) packed: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};
// Output R,G are the low and high height bytes. B,A are the dense caster id.
// Test the unrounded height in Depth16 scaled to the frame's caster range,
// independently of the 1/16-px height written to the color target.
fn map_fragment(p: ProxyVertex, local_height: f32) -> MapFragment {
    let z = local_height * p.foot_scale.w;
    if z <= 0.0 { discard; }
    let word = u32(clamp(floor(z*16.0+0.5),0.0,65535.0));
    let id = u32(p.b.w);
    let bytes = vec4<u32>(word&255u,word>>8u,id&255u,id>>8u);
    return MapFragment(vec4<f32>(bytes)/255.0,clamp(z/p.ray_bias.z,1.0/65535.0,1.0));
}
@fragment
fn fs_occlusion(p: ProxyVertex) -> MapFragment {
    let o = proxy_ray_origin(p);
    let d = vec3<f32>(p.ray_bias.xy,1.0);
    return map_fragment(p,height_rgba(p,o,d,proxy_chord(p,o,d)));
}
@fragment
fn fs_occlusion_palette(p: ProxyVertex) -> MapFragment {
    let o = proxy_ray_origin(p);
    let d = vec3<f32>(p.ray_bias.xy,1.0);
    return map_fragment(p,height_palette(p,o,d,proxy_chord(p,o,d)));
}
