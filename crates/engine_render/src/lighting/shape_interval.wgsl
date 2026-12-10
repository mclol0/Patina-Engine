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
