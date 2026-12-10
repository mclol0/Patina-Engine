// ADR-0007 §2. The host uploads linear rig colours and the same sRGB decode
// values and half-byte encode thresholds used by lighting::cpu::srgb.
fn band_light(value: f32, bands: f32) -> f32 {
    let count = max(bands, 1.0);
    return ceil(clamp(value, 0.0, 1.0) * count) / count;
}

fn wrapped_band(n: vec3<f32>, l: vec3<f32>, wrap_w: f32) -> f32 {
    let ndl = (n.x * l.x + n.y * l.y) + n.z * l.z;
    return band_light((ndl + wrap_w) / (1.0 + wrap_w), rig.params.z);
}

fn hemisphere(bounce: vec3<f32>, sky: vec3<f32>, height_normal: f32) -> vec3<f32> {
    let weight = 0.5 + 0.5 * height_normal;
    return bounce * (1.0 - weight) + sky * weight;
}

// Count thresholds <= value. Eight lookups suffice for 256 byte values.
fn encode_byte(value: f32) -> f32 {
    var result = 0u;
    for (var step = 128u; step != 0u; step = step >> 1u) {
        let trial = result + step;
        if !(value < rig.srgb[trial - 1u].y) {
            result = trial;
        }
    }
    return f32(result) / 255.0;
}

// A graded pipeline consumes this value through a second, alpha-blended R8 target.
var<private> lamp_share: f32;

fn luma709(value: vec3<f32>) -> f32 {
    return (value.r * 0.2126 + value.g * 0.7152) + value.b * 0.0722;
}

fn shade_surface(albedo: vec3<f32>, normal: vec3<f32>, p: vec3<f32>,
                 wrap_w: f32, readability: f32, visibility: vec2<f32>,
                 contact: bool, emissive: f32, tint: vec3<f32>,
                 lamp_list: u32, lamp_count: u32, relative: bool) -> vec3<f32> {
    var direct = vec3(0.0);
    var fully_visible = true;
    for (var i = 0u; i < u32(rig.lights.x); i++) {
        let light = word(2u * i);
        let ci = word(2u * i + 1u).xyz;
        var visible = 1.0;
        if light.w == 0.0 { visible = visibility.x; }
        if light.w == 1.0 { visible = visibility.y; }
        fully_visible = fully_visible && visible == 1.0;
        direct += ci * (max(visible, readability) * wrapped_band(normal, light.xyz, wrap_w));
    }

    var ao = 0.0;
    if contact {
        ao = rig.ao.y * band_light(1.0 - p.z / rig.ao.x, rig.ao.z);
    }
    let env = direct + hemisphere(rig.bounce.xyz, rig.sky.xyz, normal.z) * (1.0 - ao);
    var local = vec3(0.0);
    var reached = false;
    if rig.lights.y > 0.0 {
        for (var i = 0u; i < lamp_count; i++) {
            let address = u32(word(lamp_list + i).x);
            let sphere = word(address);
            let delta = sphere.xyz - p;
            let dist = sqrt((delta.x * delta.x + delta.y * delta.y) + delta.z * delta.z);
            let axis = word(address + 2u);
            let lb = band_light(1.0 - dist / max(sphere.w, 0.0001), axis.w);
            if lb <= 0.0 { continue; }
            let l = delta / max(dist, 0.000001);
            let spot = word(address + 3u);
            var cone = 1.0;
            if spot.z != 0.0 {
                let cosine = dot(-l, axis.xyz);
                if spot.x <= spot.y + 0.00001 {
                    cone = select(0.0, 1.0, cosine >= spot.y);
                } else {
                    let t = clamp((cosine - spot.y) / (spot.x - spot.y), 0.0, 1.0);
                    cone = t * t * (3.0 - 2.0 * t);
                }
            }
            if cone > 0.0 {
                let color = word(address + 1u);
                local += ((rig.lights.y * color.xyz) * color.w) * ((lb * cone) * wrapped_band(normal, l, wrap_w));
                reached = true;
            }
        }
    }
    let tinted = tint.x >= 0.0;
    let emission_preserves_art = select(emissive <= 1.0, emissive == 0.0, tinted);
    if relative && rig.params.w != 0.0 && fully_visible && ao == 0.0 && !reached && emission_preserves_art {
        return albedo;
    }

    let ref_n = select(vec3(0.0, 0.0, 1.0), normal, relative);
    let reference = hemisphere(rig.ref_bounce.xyz, rig.ref_sky.xyz, ref_n.z)
                  + rig.ref_ci.xyz * wrapped_band(ref_n, rig.ref_sun.xyz, wrap_w);
    let ratio = min((env + local) / (reference * rig.params.x), vec3(rig.params.y));
    let bytes = vec3<u32>(floor(clamp(albedo, vec3(0.0), vec3(1.0)) * 255.0 + 0.5));
    let art = vec3(rig.srgb[bytes.x].x, rig.srgb[bytes.y].x, rig.srgb[bytes.z].x);
    var linear = art * max(ratio, vec3(emissive));
    if tinted {
        let amount = clamp(emissive, 0.0, 1.0);
        let luma = (art.r * 0.2126 + art.g * 0.7152) + art.b * 0.0722;
        linear = (art * ratio) * (1.0 - amount) + ((rig.ao.w * luma) * tint) * amount;
    }
    let env_ratio = min(env / (reference * rig.params.x), vec3(rig.params.y));
    var share = 1.0 - luma709(env_ratio) / max(luma709(max(ratio, vec3(emissive))), 1e-6);
    if tinted {
        let mix_amount = clamp(emissive, 0.0, 1.0);
        share = 1.0 - luma709(env_ratio) / max(luma709(ratio), 1e-6);
        if mix_amount > 0.0 {
            share = 1.0 - luma709(art * env_ratio) * (1.0 - mix_amount) / max(luma709(linear), 1e-6);
        }
    }
    lamp_share = floor(clamp(share, 0.0, 1.0) * 255.0 + 0.5) / 255.0;
    return vec3(encode_byte(linear.r), encode_byte(linear.g), encode_byte(linear.b));
}
