// Input bytes are artist sRGB. Effects operate inside the active aperture.
struct Effect {
    color: vec4<f32>,
    values: vec4<f32>,
    rect: vec4<f32>,
    // Normalized screen centers and radii for optional 2D contact darkening.
    ellipses: array<vec4<f32>, 32>,
};
@group(0) @binding(0) var input_color: texture_2d<f32>;
@group(0) @binding(1) var<uniform> effect: Effect;

fn source_pixel(pixel: vec2<i32>) -> vec4<f32> {
    let lo = vec2<i32>(effect.rect.xy);
    let hi = lo + vec2<i32>(effect.rect.zw) - vec2(1);
    return textureLoad(input_color, clamp(pixel, lo, hi), 0);
}

@fragment
fn fs_effect(in: FullscreenOut) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(in.clip_position.xy);
    let uv = (vec2<f32>(pixel) + vec2(0.5) - effect.rect.xy) / effect.rect.zw;
    let original = source_pixel(pixel);
    let mode = u32(effect.values.x);
    let strength = effect.values.y;
    var amount = strength;
    var src = original;
    if mode == 1u {
        amount = select(0.0, 1.0, uv.x < strength);
    } else if mode == 2u {
        let cell = max(i32(round(strength * effect.values.z)),1);
        let anchor = vec2<i32>(effect.rect.xy);
        src = source_pixel(anchor + ((pixel-anchor)/cell)*cell);
    } else if mode == 3u {
        var shadow = 0.0;
        for(var j=0u; j<u32(effect.values.z); j++) {
            let e = effect.ellipses[j];
            let d = (uv - e.xy) / e.zw;
            shadow = max(shadow,max(1.0-dot(d,d),0.0));
        }
        amount = shadow * strength;
    } else if mode == 4u {
        let radius = i32(round(effect.values.w * clamp(abs(uv.y-strength) - effect.values.z, 0.0, 1.0)));
        if radius == 0 {return original;}
        var blur = vec4(0.0);
        for(var y=-1; y<=1; y++) {
            for(var x=-1; x<=1; x++) {blur += source_pixel(pixel + vec2(x,y)*radius);}
        }
        return blur / 9.0;
    }
    return vec4(mix(src.rgb, effect.color.rgb, amount * effect.color.a), src.a);
}
