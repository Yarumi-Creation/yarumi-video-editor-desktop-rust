// Gradients, geometric patterns and noise: the WGSL version of pattern.rs.

struct Look {
    colour_a: vec4f,
    colour_b: vec4f,
    centre: vec2f,
    // Sine and cosine of the angle.
    turn: vec2f,
    // Pixels per repeat.
    size: f32,
    shift: f32,
    soft: f32,
    kind: f32,
    detail: f32,
    seed: f32,
    // Sixteen bars of a spectrum.
    bands: array<vec4f, 4>,
}

@group(0) @binding(0) var<uniform> look: Look;
@group(0) @binding(2) var dst: texture_storage_2d<rgba8unorm, write>;

const TAU: f32 = 6.2831853;

fn tri(t: f32) -> f32 {
    return abs((t - floor(t)) * 2.0 - 1.0);
}

fn hash(p: vec3i, seed: u32) -> u32 {
    let q = bitcast<vec3u>(p);
    var h = (q.x * 0x8da6b343u) ^ (q.y * 0xd8163841u) ^ (q.z * 0xcb1ab31fu) ^ (seed * 0x9e3779b9u);
    h = (h ^ (h >> 16u)) * 0x85ebca6bu;
    h = (h ^ (h >> 13u)) * 0xc2b2ae35u;
    return h ^ (h >> 16u);
}

fn corner(i: vec3i, f: vec3f, d: vec3i, seed: u32) -> f32 {
    let h = hash(i + d, seed) & 15u;
    let p = f - vec3f(d);
    let a = select(p.y, p.x, h < 8u);
    let b = select(select(p.z, p.x, h == 12u || h == 14u), p.y, h < 4u);
    return select(-a, a, (h & 1u) == 0u) + select(-b, b, (h & 2u) == 0u);
}

fn noise(p: vec3f, seed: u32) -> f32 {
    let i = vec3i(floor(p));
    let f = p - floor(p);
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let near = mix(
        mix(corner(i, f, vec3i(0, 0, 0), seed), corner(i, f, vec3i(1, 0, 0), seed), u.x),
        mix(corner(i, f, vec3i(0, 1, 0), seed), corner(i, f, vec3i(1, 1, 0), seed), u.x),
        u.y,
    );
    let far = mix(
        mix(corner(i, f, vec3i(0, 0, 1), seed), corner(i, f, vec3i(1, 0, 1), seed), u.x),
        mix(corner(i, f, vec3i(0, 1, 1), seed), corner(i, f, vec3i(1, 1, 1), seed), u.x),
        u.y,
    );
    return mix(near, far, u.z);
}

fn fractal(q: vec2f, creased: bool) -> f32 {
    var sum = 0.0;
    var total = 0.0;
    var amp = 1.0;
    var freq = 1.0;
    for (var i = 0u; i < u32(look.detail); i++) {
        let n = noise(vec3f(q * freq, look.shift), u32(look.seed) + i * 7919u);
        sum += amp * select(n, abs(n), creased);
        total += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    return sum / total;
}

fn place(cell: vec3i) -> f32 {
    let turn = f32(hash(cell, u32(look.seed)) & 0xffffu) / 65536.0 + look.shift;
    return 0.5 + 0.4 * sin((turn - floor(turn)) * TAU);
}

fn cells(q: vec2f) -> f32 {
    let c = floor(q);
    var best = 8.0;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let cell = vec2i(c) + vec2i(dx, dy);
            let p = c + vec2f(f32(dx), f32(dy)) + vec2f(place(vec3i(cell, 0)), place(vec3i(cell, 1)));
            best = min(best, length(p - q));
        }
    }
    return best;
}

const BAR: f32 = 8.0;

fn bars(q: vec2f) -> f32 {
    let x = q.x + 8.0;
    let b = floor(x);
    if b < 0.0 || b >= 16.0 {
        return 1.0;
    }
    let i = u32(b);
    let tall = max(look.bands[i / 4u][i % 4u] * BAR / 2.0, 0.05);
    return 0.5 + max(abs(x - b - 0.5) - 0.4, abs(q.y - BAR / 2.0 + tall) - tall);
}

fn field(q: vec2f) -> f32 {
    let x = q.x + look.shift;
    switch u32(look.kind) {
        case 0u: { return x + 0.5; }
        case 1u: { return length(q) * 2.0 + look.shift; }
        case 2u: {
            let t = atan2(q.y, q.x) / TAU + look.shift;
            return t - floor(t);
        }
        case 3u: { return tri(x); }
        case 4u: { return tri(length(q) - look.shift); }
        case 5u: { return tri(x + 0.25 * sin(q.y * TAU)); }
        case 6u: { return 0.5 + 0.5 * (tri(x) * 2.0 - 1.0) * (tri(q.y) * 2.0 - 1.0); }
        case 7u: {
            let v = max(tri(x), tri(q.y));
            let v2 = v * v;
            return v2 * v2 * v2 * v2;
        }
        case 8u: {
            let p = vec2f(x, q.y);
            return 1.0 - 2.0 * length(p - floor(p) - 0.5);
        }
        case 9u: { return 0.5 + 0.8 * fractal(q, false); }
        case 10u: { return 1.8 * fractal(q, true); }
        case 11u: { return cells(q); }
        default: { return bars(vec2f(x, q.y)); }
    }
}

@compute @workgroup_size(8, 8)
fn pattern(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(dst);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let d = vec2f(id.xy) + 0.5 - look.centre;
    let q = vec2f(d.x * look.turn.y + d.y * look.turn.x, d.y * look.turn.y - d.x * look.turn.x) / look.size;
    let v = clamp(field(q), 0.0, 1.0);
    let t = clamp((v - 0.5) / look.soft + 0.5, 0.0, 1.0);
    textureStore(dst, vec2i(id.xy), round(look.colour_a + (look.colour_b - look.colour_a) * t) / 255.0);
}
