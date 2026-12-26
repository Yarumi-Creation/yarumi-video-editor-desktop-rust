// @name Heat distortion
// @about Shimmering air that rises from the bottom of the picture
// @param amount 0 0.05 0.01 Amount
// @param scale 2 60 18 Fineness
// @param speed 0 5 1.2 Speed
// @param height 0.1 2 1 Height
// @param haze 0 1 0.4 Haze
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

fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    // Tongues of air are taller than wide, and the small ones rise faster.
    let q = uv * vec2f(size.x / size.y, 0.4) * p.scale;
    let rise = time * p.speed;
    let push = vec2f(
        smooth_noise(q + vec2f(0.0, rise)) + 0.5 * smooth_noise(q * 2.3 + vec2f(7.0, rise * 2.0)),
        0.5 * smooth_noise(q + vec2f(31.0, rise)),
    );
    let strength = smoothstep(1.0 - p.height, 1.0, uv.y) * p.amount;
    let at = uv + push * strength;
    var sum = vec4f(0.0);
    for (var i = -2; i <= 2; i++) {
        let c = pick(at + vec2f(0.0, f32(i)) * strength * p.haze * 0.4);
        sum += vec4f(c.rgb * c.a, c.a);
    }
    return vec4f(sum.rgb / max(sum.a, 0.0001), sum.a / 5.0);
}
