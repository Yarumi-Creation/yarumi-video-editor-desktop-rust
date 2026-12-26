// @name Turbulent displacement
// @about Bends the picture with moving noise; small amounts look like hot air
// @param amount 0 0.3 0.04 Amount
// @param scale 1 40 6 Fineness
// @param speed 0 5 0.6 Speed
fn random(cell: vec2f) -> f32 {
    return fract(sin(dot(cell, vec2f(127.1, 311.7))) * 43758.547);
}

fn smooth_noise(q: vec2f) -> f32 {
    let cell = floor(q);
    let f = q - cell;
    let u = f * f * (3.0 - 2.0 * f);
    let top = mix(random(cell), random(cell + vec2f(1.0, 0.0)), u.x);
    let low = mix(random(cell + vec2f(0.0, 1.0)), random(cell + vec2f(1.0, 1.0)), u.x);
    return mix(top, low, u.y) - 0.5;
}

fn layered(q: vec2f) -> f32 {
    return smooth_noise(q) + 0.5 * smooth_noise(q * 2.1 + 5.0) + 0.25 * smooth_noise(q * 4.3 + 9.0);
}

fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let q = uv * vec2f(size.x / size.y, 1.0) * p.scale;
    let drift = time * p.speed;
    let push = vec2f(layered(q + vec2f(0.0, drift)), layered(q + vec2f(40.0, 17.0 + drift)));
    return pick(uv + push * p.amount);
}
