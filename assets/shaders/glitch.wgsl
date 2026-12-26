// @name Digital glitch
// @about Slices jump sideways and their colours come apart, changing several times a second
// @param amount 0 0.5 0.08 Amount
// @param slices 2 200 24 Slices
// @param rate 0.5 30 8 Changes per second
// @param share 0 1 0.35 Share of slices
fn random(a: f32, b: f32) -> f32 {
    return fract(sin(a * 91.17 + b * 47.63) * 9631.53);
}

fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let step = floor(time * p.rate);
    let slice = floor(uv.y * p.slices);
    let hit = select(0.0, 1.0, random(slice, step) < p.share);
    let push = (random(slice + 7.0, step) - 0.5) * 2.0 * p.amount * hit;
    let split = p.amount * 0.15 * hit;
    let g = pick(vec2f(fract(uv.x + push), uv.y));
    let r = pick(vec2f(fract(uv.x + push + split), uv.y));
    let b = pick(vec2f(fract(uv.x + push - split), uv.y));
    return vec4f(r.r, g.g, b.b, g.a);
}
