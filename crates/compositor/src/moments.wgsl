// Adds one of a layer's pictures to their sum: the WGSL version of moments.rs (`draw`). Colours are multiplied by alpha.

// What to do (0 even, 1 guided, 2 alike), then its numbers; see `moments::pass`.
@group(0) @binding(0) var<uniform> u: vec4f;
@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var second: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let at = vec2i(pos.xy);
    let p = textureLoad(picture, at, 0);
    if u.x < 0.5 {
        return p * u.y;
    }
    let c = textureLoad(second, at, 0);
    if u.x < 1.5 {
        let light = clamp(dot(c.rgb, vec3f(0.2126, 0.7152, 0.0722)), 0.0, 1.0);
        return p * max(1.0 - abs(light * u.z - u.y), 0.0);
    }
    let last = vec2i(textureDimensions(picture)) - 1;
    var off = vec4f(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let near = clamp(at + vec2i(x, y), vec2i(0), last);
            off += (textureLoad(picture, near, 0) - textureLoad(second, near, 0)) / 9.0;
        }
    }
    let like = exp(-dot(off, off) / (u.z * u.z));
    return mix(c, p, like) * u.y;
}
