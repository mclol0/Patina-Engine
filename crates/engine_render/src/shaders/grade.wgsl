// LightingAndGrade: 3D LUT colour grade of the SceneTarget at internal resolution.
// The SceneTarget holds raw sRGB bytes (ADR-0002 section 2), so the grade maps bytes to bytes.
// Every texel is read with textureLoad (no sampler): the pass never filters or moves pixels.
// LUT strip (grade.rs): width N*N, height N; texel (b*N + r, g) = output for node (r, g, b);
// node i sits at byte (i*510 + N-1) / (2*(N-1)). Trilinear in byte space: identity is exact.

struct GradeUniform {
    blend: f32,
    strength: f32,
    lut_size: u32,
    bypass: f32,
};

@group(0) @binding(0) var<uniform> grade: GradeUniform;
@group(0) @binding(1) var src_scene: texture_2d<f32>;
@group(0) @binding(2) var lut_a: texture_2d<f32>;
@group(0) @binding(3) var lut_b: texture_2d<f32>;
@group(0) @binding(4) var lamp_share_map: texture_2d<f32>;

fn lut_node(i: i32, n: i32) -> i32 {
    return (i * 510 + (n - 1)) / (2 * (n - 1));
}

struct LutAxis {
    i0: i32,
    f: f32,
};

// Lower node and weight of byte v (0..=255) along one axis: x0 <= v <= x1.
fn lut_axis(v: i32, n: i32) -> LutAxis {
    let i0 = min(v * (n - 1) / 255, n - 2);
    let x0 = lut_node(i0, n);
    let x1 = lut_node(i0 + 1, n);
    var axis: LutAxis;
    axis.i0 = i0;
    axis.f = f32(v - x0) / f32(x1 - x0);
    return axis;
}

// Explicit a*(1-t) + b*t (not mix()) so the CPU mirror in grade.rs uses the same operations.
fn lerp3(a: vec3<f32>, b: vec3<f32>, t: f32) -> vec3<f32> {
    return a * (1.0 - t) + b * t;
}

fn load_a(r: i32, g: i32, b: i32, n: i32) -> vec3<f32> {
    return textureLoad(lut_a, vec2<i32>(b * n + r, g), 0).rgb;
}

fn load_b(r: i32, g: i32, b: i32, n: i32) -> vec3<f32> {
    return textureLoad(lut_b, vec2<i32>(b * n + r, g), 0).rgb;
}

fn sample_a(r: LutAxis, g: LutAxis, b: LutAxis, n: i32) -> vec3<f32> {
    let c00 = lerp3(load_a(r.i0, g.i0, b.i0, n), load_a(r.i0 + 1, g.i0, b.i0, n), r.f);
    let c10 = lerp3(load_a(r.i0, g.i0 + 1, b.i0, n), load_a(r.i0 + 1, g.i0 + 1, b.i0, n), r.f);
    let c01 = lerp3(load_a(r.i0, g.i0, b.i0 + 1, n), load_a(r.i0 + 1, g.i0, b.i0 + 1, n), r.f);
    let c11 = lerp3(load_a(r.i0, g.i0 + 1, b.i0 + 1, n), load_a(r.i0 + 1, g.i0 + 1, b.i0 + 1, n), r.f);
    return lerp3(lerp3(c00, c10, g.f), lerp3(c01, c11, g.f), b.f);
}

fn sample_b(r: LutAxis, g: LutAxis, b: LutAxis, n: i32) -> vec3<f32> {
    let c00 = lerp3(load_b(r.i0, g.i0, b.i0, n), load_b(r.i0 + 1, g.i0, b.i0, n), r.f);
    let c10 = lerp3(load_b(r.i0, g.i0 + 1, b.i0, n), load_b(r.i0 + 1, g.i0 + 1, b.i0, n), r.f);
    let c01 = lerp3(load_b(r.i0, g.i0, b.i0 + 1, n), load_b(r.i0 + 1, g.i0, b.i0 + 1, n), r.f);
    let c11 = lerp3(load_b(r.i0, g.i0 + 1, b.i0 + 1, n), load_b(r.i0 + 1, g.i0 + 1, b.i0 + 1, n), r.f);
    return lerp3(lerp3(c00, c10, g.f), lerp3(c01, c11, g.f), b.f);
}

@fragment
fn fs_grade(in: FullscreenOut) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(src_scene));
    let texel = min(vec2<i32>(floor(in.uv * vec2<f32>(size))), size - vec2<i32>(1));
    let src = textureLoad(src_scene, texel, 0);
    let v = vec3<i32>(floor(src.rgb * 255.0 + vec3<f32>(0.5)));
    let n = i32(grade.lut_size);
    let r = lut_axis(v.x, n);
    let g = lut_axis(v.y, n);
    let b = lut_axis(v.z, n);
    var graded = sample_a(r, g, b, n);
    if (grade.blend > 0.0) {
        graded = lerp3(graded, sample_b(r, g, b, n), grade.blend);
    }
    var strength = grade.strength;
    if grade.bypass > 0.0 {
        strength *= 1.0 - grade.bypass * textureLoad(lamp_share_map, texel, 0).r;
    }
    let mixed = lerp3(vec3<f32>(v) / 255.0, graded, strength);
    // Round to the byte here so every backend's float -> unorm8 conversion is exact.
    let bytes = floor(clamp(mixed, vec3<f32>(0.0), vec3<f32>(1.0)) * 255.0 + vec3<f32>(0.5));
    return vec4<f32>(bytes / 255.0, src.a);
}
