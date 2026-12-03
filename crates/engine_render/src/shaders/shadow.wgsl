// World2d shadow mask. Target: R8Unorm, blend Max(One, One), no depth.
// Shadow instances reuse SpriteInstance: tint.x = alpha cutoff, tested on the texel's own alpha
// (the CPU's opaque bounds use the same rule, so the mask never depends on the sprite tint).
// Every covered texel writes 1.0, so overlapping casters never accumulate.
//
// Silhouettes rasterise through `vs_shadow` and evaluate parallelogram coverage + source texel
// lookup at the centre of the art texel (`div_euclid(target_origin + frag_px, density)`), so at
// `scene_density > 1` every `D x D` art block in the mask is 100% uniform while `scene_density == 1`
// is bit-for-bit identical to direct texel-centre evaluation.

struct ShadowGridUniform {
    target_origin: vec2<i32>,
    density: i32,
    art_zoom: f32,
};

@group(2) @binding(0) var<uniform> shadow_grid: ShadowGridUniform;

struct ShadowVertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) origin: vec2<f32>,
    // x: width (axis_x.x), y: shear dx (axis_y.x), z: height (axis_y.y)
    @location(1) geom: vec3<f32>,
    @location(2) uv_rect: vec4<f32>,
    // x: alpha cutoff (tint.x), y: palette row (depth.y)
    @location(3) params: vec2<f32>,
};

@vertex
fn vs_shadow(@builtin(vertex_index) vertex_index: u32, instance: InstanceInput) -> ShadowVertexOutput {
    let corner = vec2<f32>(f32(vertex_index & 1u), f32((vertex_index >> 1u) & 1u));
    let pad = select(0.0, 1.0 / max(shadow_grid.art_zoom, 1.0), shadow_grid.density > 1);
    let min_x = instance.origin.x + min(0.0, instance.axis_y.x) - pad;
    let max_x = instance.origin.x + instance.axis_x.x + max(0.0, instance.axis_y.x) + pad;
    let min_y = instance.origin.y - pad;
    let max_y = instance.origin.y + instance.axis_y.y + pad;
    let world = vec2<f32>(mix(min_x, max_x, corner.x), mix(min_y, max_y, corner.y));
    var out: ShadowVertexOutput;
    out.clip_position = camera.view_proj * vec4<f32>(world, instance.depth.x, 1.0);
    out.origin = instance.origin;
    out.geom = vec3<f32>(instance.axis_x.x, instance.axis_y.x, instance.axis_y.y);
    out.uv_rect = instance.uv_rect;
    out.params = vec2<f32>(instance.tint.x, instance.depth.y);
    return out;
}

fn shadow_div_euclid_1(a: i32, d: i32) -> i32 {
    let q = a / d;
    if (a - q * d < 0) {
        return q - 1;
    }
    return q;
}

struct ShadowSample {
    inside: bool,
    uv: vec2<f32>,
};

fn shadow_art_uv(
    frag: vec4<f32>,
    origin: vec2<f32>,
    geom: vec3<f32>,
    uv_rect: vec4<f32>,
) -> ShadowSample {
    let st = vec2<i32>(floor(frag.xy));
    let wt = shadow_grid.target_origin + st;
    let d = max(shadow_grid.density, 1);
    let art = vec2<i32>(shadow_div_euclid_1(wt.x, d), shadow_div_euclid_1(wt.y, d));
    let w_center = (vec2<f32>(art) + vec2<f32>(0.5)) / max(shadow_grid.art_zoom, 1.0);
    let v = (w_center.y - origin.y) / max(geom.z, 0.0001);
    let u = (w_center.x - origin.x - geom.y * v) / max(geom.x, 0.0001);
    var out: ShadowSample;
    out.inside = u >= 0.0 && u < 1.0 && v >= 0.0 && v < 1.0;
    let clamped = clamp(vec2<f32>(u, v), vec2<f32>(0.0), vec2<f32>(1.0));
    out.uv = mix(uv_rect.xy, uv_rect.zw, clamped);
    return out;
}

fn shadow_texel_coord(uv: vec2<f32>, tex_size: vec2<i32>) -> vec2<i32> {
    return clamp(
        vec2<i32>(floor(uv * vec2<f32>(tex_size))),
        vec2<i32>(0),
        tex_size - vec2<i32>(1),
    );
}

@fragment
fn fs_shadow(in: ShadowVertexOutput) -> @location(0) vec4<f32> {
    let s = shadow_art_uv(in.clip_position, in.origin, in.geom, in.uv_rect);
    let tex_size = vec2<i32>(textureDimensions(sprite_texture));
    let a = textureLoad(sprite_texture, shadow_texel_coord(s.uv, tex_size), 0).a;
    if (!s.inside || a <= in.params.x) {
        discard;
    }
    return vec4<f32>(1.0, 0.0, 0.0, 1.0);
}

@fragment
fn fs_shadow_palette(in: ShadowVertexOutput) -> @location(0) vec4<f32> {
    let s = shadow_art_uv(in.clip_position, in.origin, in.geom, in.uv_rect);
    let tex_size = vec2<i32>(textureDimensions(sprite_texture));
    let index = textureLoad(sprite_texture, shadow_texel_coord(s.uv, tex_size), 0).r;
    let pal_size = vec2<i32>(textureDimensions(palette_texture));
    let slot = clamp(i32(round(index * 255.0)), 0, pal_size.x - 1);
    let row = clamp(i32(round(in.params.y)), 0, pal_size.y - 1);
    let a = textureLoad(palette_texture, vec2<i32>(slot, row), 0).a;
    if (!s.inside || a <= in.params.x) {
        discard;
    }
    return vec4<f32>(1.0, 0.0, 0.0, 1.0);
}

@fragment
fn fs_shadow_contact(in: VertexOutput) -> @location(0) vec4<f32> {
    // Contacts arrive as one 1-art-texel-tall (`D` scene texels) instance per ellipse row whose
    // span the CPU took from Pillow's ellipse fill (`pillow_ellipse_rows`), snapped to `1 / art_zoom`.
    return vec4<f32>(1.0, 0.0, 0.0, 1.0);
}
