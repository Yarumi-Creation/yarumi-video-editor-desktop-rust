// Per-layer effects before compositing, the WGSL versions of key.rs, lut.rs, the colour tables and
// blur.rs. One invocation per pixel; textures are 8-bit RGBA like the CPU path.

struct Fx {
    // Key: 0 none, 1 by colour, 2 dark parts, 3 bright parts; key chroma direction (x, y), key chroma length, tolerance, tolerance + softness,
    // spill, dominant channel.
    key_on: f32,
    kdir_x: f32,
    kdir_y: f32,
    klen: f32,
    t0: f32,
    t1: f32,
    spill: f32,
    dom: f32,
    // 3D LUT: on, size, domain min (rgb), domain max (rgb); colour tables: on.
    lut_on: f32,
    lut_size: f32,
    tables_on: f32,
    // Track matte: 0 none, 1 alpha, 2 alpha inverted, 3 luma, 4 luma inverted.
    matte: f32,
    lut_min: vec4f,
    lut_max: vec4f,
    // Blur: Gaussian sigma in pixels, direction (1,0) or (0,1); sharpen amount.
    sigma: f32,
    dir_x: f32,
    dir_y: f32,
    amount: f32,
}

@group(0) @binding(0) var<uniform> fx: Fx;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var dst: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(3) var lut: texture_3d<f32>;
@group(0) @binding(4) var tables: texture_2d<f32>;
// Sharpen: the blurred copy of `src`. Flatten: the matte's canvas.
@group(0) @binding(5) var blurred: texture_2d<f32>;

fn byte(v: f32) -> f32 {
    return round(clamp(v, 0.0, 1.0) * 255.0);
}

fn chroma(c: vec3f) -> vec2f {
    return vec2f(-0.1146 * c.r - 0.3854 * c.g + 0.5 * c.b, 0.5 * c.r - 0.4542 * c.g - 0.0458 * c.b);
}

fn lut_at(i: vec3i) -> vec3f {
    return textureLoad(lut, i, 0).rgb;
}

fn apply_lut(c: vec3f) -> vec3f {
    let n = fx.lut_size - 1.0;
    let t = clamp((c - fx.lut_min.rgb) / (fx.lut_max.rgb - fx.lut_min.rgb), vec3f(0.0), vec3f(1.0)) * n;
    let i = vec3i(min(floor(t), vec3f(fx.lut_size - 2.0)));
    let f = t - vec3f(i);
    let c00 = mix(lut_at(i), lut_at(i + vec3i(1, 0, 0)), f.r);
    let c10 = mix(lut_at(i + vec3i(0, 1, 0)), lut_at(i + vec3i(1, 1, 0)), f.r);
    let c01 = mix(lut_at(i + vec3i(0, 0, 1)), lut_at(i + vec3i(1, 0, 1)), f.r);
    let c11 = mix(lut_at(i + vec3i(0, 1, 1)), lut_at(i + vec3i(1, 1, 1)), f.r);
    return mix(mix(c00, c10, f.g), mix(c01, c11, f.g), f.b);
}

@compute @workgroup_size(8, 8)
fn colour(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(src);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    // Bytes (0..255), rounded after each stage exactly as the CPU path stores 8-bit pixels.
    var px = round(textureLoad(src, vec2i(id.xy), 0) * 255.0);
    if fx.key_on > 0.5 {
        let c = chroma(px.rgb / 255.0);
        let along = (c.x * fx.kdir_x + c.y * fx.kdir_y) / fx.klen;
        let across = abs(c.x * fx.kdir_y - c.y * fx.kdir_x) / fx.klen;
        let light = dot(px.rgb, vec3f(0.2126, 0.7152, 0.0722)) / 255.0;
        var d = sqrt(across * across + 0.25 * pow(min(along, 1.0) - 1.0, 2.0));
        if fx.key_on > 2.5 {
            d = 1.0 - light;
        } else if fx.key_on > 1.5 {
            d = light;
        }
        let t = clamp((d - fx.t0) / (fx.t1 - fx.t0), 0.0, 1.0);
        px.a = round(px.a * t * t * (3.0 - 2.0 * t));
        let dom = u32(fx.dom);
        let limit = (px[(dom + 1u) % 3u] + px[(dom + 2u) % 3u]) / 2.0;
        if fx.spill > 0.0 && px[dom] > limit {
            px[dom] = round(limit + (px[dom] - limit) * (1.0 - fx.spill));
        }
    }
    if fx.lut_on > 0.5 {
        let c = apply_lut(px.rgb / 255.0);
        px = vec4f(byte(c.r), byte(c.g), byte(c.b), px.a);
    }
    if fx.tables_on > 0.5 {
        px = vec4f(
            round(textureLoad(tables, vec2i(i32(px.r), 0), 0).r * 255.0),
            round(textureLoad(tables, vec2i(i32(px.g), 0), 0).g * 255.0),
            round(textureLoad(tables, vec2i(i32(px.b), 0), 0).b * 255.0),
            px.a,
        );
    }
    textureStore(dst, vec2i(id.xy), px / 255.0);
}

// A key's edge, alpha only (same maths as key.rs::edges); `amount` says which step: 1 grow by `sigma` pixels (below
// zero shrink) along one axis, 2 soften along one axis, 3 show the alpha as a picture.
@compute @workgroup_size(8, 8)
fn edge(@builtin(global_invocation_id) id: vec3u) {
    let size = vec2i(textureDimensions(src));
    let p = vec2i(id.xy);
    if p.x >= size.x || p.y >= size.y {
        return;
    }
    let c = textureLoad(src, p, 0);
    if fx.amount > 2.5 {
        textureStore(dst, p, vec4f(c.aaa, 1.0));
        return;
    }
    let soften = fx.amount > 1.5;
    let r = i32(select(abs(fx.sigma), ceil(3.0 * fx.sigma), soften));
    let d = vec2i(i32(fx.dir_x), i32(fx.dir_y));
    var most = 0.0;
    var least = 1.0;
    var sum = 0.0;
    var weight = 0.0;
    for (var i = -r; i <= r; i++) {
        let a = textureLoad(src, clamp(p + d * i, vec2i(0), size - 1), 0).a;
        let w = exp(-f32(i * i) / (2.0 * fx.sigma * fx.sigma));
        most = max(most, a);
        least = min(least, a);
        sum += w * a;
        weight += w;
    }
    let a = select(select(least, most, fx.sigma > 0.0), round(sum / weight * 255.0) / 255.0, soften);
    textureStore(dst, p, vec4f(c.rgb, a));
}

// One axis of a separable Gaussian (taps out to 3 sigma, edges repeat the border pixel).
@compute @workgroup_size(8, 8)
fn blur(@builtin(global_invocation_id) id: vec3u) {
    let size = vec2i(textureDimensions(src));
    let p = vec2i(id.xy);
    if p.x >= size.x || p.y >= size.y {
        return;
    }
    let r = i32(ceil(3.0 * fx.sigma));
    let d = vec2i(i32(fx.dir_x), i32(fx.dir_y));
    var sum = vec4f(0.0);
    var weight = 0.0;
    for (var i = -r; i <= r; i++) {
        let w = exp(-f32(i * i) / (2.0 * fx.sigma * fx.sigma));
        sum += w * textureLoad(src, clamp(p + d * i, vec2i(0), size - 1), 0);
        weight += w;
    }
    textureStore(dst, p, round(sum / weight * 255.0) / 255.0);
}

// Unsharp mask: colour + amount × (colour − blurred colour); alpha kept.
@compute @workgroup_size(8, 8)
fn sharpen(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(src);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let px = round(textureLoad(src, vec2i(id.xy), 0) * 255.0);
    let b = round(textureLoad(blurred, vec2i(id.xy), 0) * 255.0);
    let rgb = clamp(round(px.rgb + fx.amount * (px.rgb - b.rgb)), vec3f(0.0), vec3f(255.0));
    textureStore(dst, vec2i(id.xy), vec4f(rgb, px.a) / 255.0);
}

// A transparent canvas (premultiplied) as the straight 8-bit picture the CPU path makes, cut out by a matte
// canvas of the same size (same maths as lib.rs::matte_coverage). A 1x1 matte stands for one showing nothing.
@compute @workgroup_size(8, 8)
fn flatten(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(src);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let c = textureLoad(src, vec2i(id.xy), 0);
    var a = clamp(c.a, 0.0, 1.0);
    let rgb = select(vec3f(0.0), clamp(c.rgb / max(a, 1e-6), vec3f(0.0), vec3f(1.0)), a > 0.0);
    if fx.matte > 0.5 {
        let m = textureLoad(blurred, vec2i(min(id.xy, textureDimensions(blurred) - 1u)), 0);
        var k = select(m.a, dot(m.rgb, vec3f(0.2126, 0.7152, 0.0722)), fx.matte > 2.5);
        if fx.matte == 2.0 || fx.matte == 4.0 {
            k = 1.0 - k;
        }
        a *= clamp(k, 0.0, 1.0);
    }
    textureStore(dst, vec2i(id.xy), vec4f(rgb, a));
}
