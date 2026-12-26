// One square per particle: the WGSL version of particles.rs (`coverage` and `draw`).

struct Dot {
    // Its middle, and half its width and height as vectors, in canvas pixels.
    @location(0) middle: vec2f,
    @location(1) u: vec2f,
    @location(2) v: vec2f,
    @location(3) colour: vec4f,
    // Canvas width and height, look, whether light adds up.
    @location(4) canvas: vec4f,
}

struct Out {
    @builtin(position) pos: vec4f,
    // -1..1 from the middle to the edges.
    @location(0) p: vec2f,
    @location(1) @interpolate(flat) colour: vec4f,
    @location(2) @interpolate(flat) px: f32,
    @location(3) @interpolate(flat) look: f32,
}

@group(0) @binding(0) var sprite: texture_2d<f32>;
@group(0) @binding(1) var smooth_sampler: sampler;

@vertex
fn vs(@builtin(vertex_index) i: u32, d: Dot) -> Out {
    let corner = vec2f(f32(i & 1u), f32(i >> 1u)) * 2.0 - 1.0;
    let half = vec2f(length(d.u), length(d.v));
    // A pixel more on each side, for smooth edges.
    let p = corner * (1.0 + 1.0 / half);
    let at = d.middle + d.u * p.x + d.v * p.y;
    var o: Out;
    o.pos = vec4f(at.x / d.canvas.x * 2.0 - 1.0, 1.0 - at.y / d.canvas.y * 2.0, 0.0, 1.0);
    o.p = p;
    o.colour = d.colour;
    o.px = min(half.x, half.y);
    o.look = d.canvas.z;
    return o;
}

fn side(v: f32, px: f32) -> f32 {
    return clamp((1.0 - abs(v)) * px + 0.5, 0.0, 1.0);
}

@fragment
fn fs(in: Out) -> @location(0) vec4f {
    let r = length(in.p);
    let c = in.colour;
    var a = 1.0;
    if in.look < 0.5 {
        let k = max(1.0 - r * r, 0.0);
        a = k * k;
    } else if in.look < 1.5 {
        a = clamp((1.0 - r) * in.px + 0.5, 0.0, 1.0);
    } else if in.look < 2.5 {
        a = side(in.p.x, in.px) * side(in.p.y, in.px);
    } else if in.look < 3.5 {
        a = clamp((0.12 - abs(r - 0.88)) * in.px + 0.5, 0.0, 1.0);
    } else if in.look < 4.5 {
        a = clamp((1.0 - sqrt(abs(in.p.x)) - sqrt(abs(in.p.y))) * 2.0, 0.0, 1.0);
    } else {
        if max(abs(in.p.x), abs(in.p.y)) > 1.0 {
            discard;
        }
        let s = textureSampleLevel(sprite, smooth_sampler, (in.p + 1.0) / 2.0, 0.0);
        return vec4f(s.rgb * c.rgb * c.a, s.a * c.a);
    }
    a *= c.a;
    return vec4f(c.rgb * a, a);
}
