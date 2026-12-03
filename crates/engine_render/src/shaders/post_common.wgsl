// Shared by every native-resolution pass (ADR-0006). CPU mirrors with the same names: post.rs.
struct PostView {
    surface_size: vec2<f32>,
    px_per_logical: vec2<f32>,
    dst_origin: vec2<i32>,
    dst_size: vec2<i32>,
    shift: vec2<i32>,
    texel_upscale: i32,
    zoom: f32,
    scene_origin: vec2<f32>,
    sub_texel_frac: vec2<f32>,
    scene_size: vec2<f32>,
    _pad: vec2<f32>,
    globals: vec4<f32>,
};

@group(0) @binding(0) var<uniform> post_view: PostView;

fn post_frag_pixel(frag: vec4<f32>) -> vec2<i32> {
    return vec2<i32>(floor(frag.xy));
}

fn post_raw_scale() -> vec2<f32> {
    return max(vec2<f32>(post_view.dst_size) / post_view.scene_size, vec2<f32>(0.0001));
}

// Continuous SceneTarget texel coordinate (margin included) of continuous output position x.
// floor() of it is exactly the texel composite.wgsl shows there (integer branch :66-78,
// nearest tap of the sharp-bilinear branch :80-119).
fn post_pixel_to_texel(x: vec2<f32>) -> vec2<f32> {
    let d = x - vec2<f32>(post_view.dst_origin);
    if (post_view.texel_upscale > 0) {
        return (d + vec2<f32>(post_view.shift)) / f32(post_view.texel_upscale) + vec2<f32>(1.0);
    }
    return d / post_raw_scale() + post_view.sub_texel_frac + vec2<f32>(1.0);
}

fn post_texel_to_pixel(t: vec2<f32>) -> vec2<f32> {
    let o = vec2<f32>(post_view.dst_origin);
    if (post_view.texel_upscale > 0) {
        return (t - vec2<f32>(1.0)) * f32(post_view.texel_upscale) - vec2<f32>(post_view.shift) + o;
    }
    return (t - vec2<f32>(1.0) - post_view.sub_texel_frac) * post_raw_scale() + o;
}

fn post_scene_texel(p: vec2<i32>) -> vec2<f32> {
    return post_pixel_to_texel(vec2<f32>(p) + vec2<f32>(0.5));
}

fn post_texel_to_world(t: vec2<f32>) -> vec2<f32> {
    return (post_view.scene_origin + t) / post_view.zoom;
}

fn post_world_to_texel(w: vec2<f32>) -> vec2<f32> {
    return w * post_view.zoom - post_view.scene_origin;
}

fn post_visible_min() -> vec2<i32> {
    return max(post_view.dst_origin, vec2<i32>(0));
}

fn post_visible_max() -> vec2<i32> {
    return min(post_view.dst_origin + post_view.dst_size, vec2<i32>(post_view.surface_size));
}

fn post_is_visible(p: vec2<i32>) -> bool {
    return all(p >= post_visible_min()) && all(p < post_visible_max());
}

// Whole logical px between p and the nearest edge of aperture ∩ output (0 on the edge row).
fn post_logical_px_from_edge(p: vec2<i32>) -> f32 {
    let lo = post_visible_min();
    let hi = post_visible_max() - vec2<i32>(1);
    let l = floor(vec2<f32>(min(p - lo, hi - p)) / post_view.px_per_logical);
    return min(l.x, l.y);
}

fn luma601(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.299, 0.587, 0.114));
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}
