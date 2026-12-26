// @name Lens flare
// @about A light with a streak, a ring and reflections across the picture
// @param x 0 1 0.25 Light across
// @param y 0 1 0.25 Light down
// @param strength 0 3 1 Strength
// @param extent 0.2 3 1 Size
// @param streak 0 2 0.6 Streak
// @param ghosts 0 2 0.7 Reflections
// @param warmth 0 1 0.6 Warmth
fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let aspect = vec2f(size.x / size.y, 1.0);
    let q = (uv - 0.5) * aspect;
    let source = (vec2f(p.x, p.y) - 0.5) * aspect;
    let tint = mix(vec3f(0.55, 0.75, 1.0), vec3f(1.0, 0.75, 0.45), p.warmth);
    let d = (q - source) / p.extent;
    let r = length(d);

    var light = mix(tint, vec3f(1.0), exp(-r * 25.0)) * (exp(-r * 22.0) * 1.6 + 0.25 * exp(-r * 5.0));
    light += tint * p.streak * exp(-abs(d.y) * 160.0) * exp(-abs(d.x) * 2.5);
    // Red, green and blue bend differently in glass, so the ring is a thin rainbow.
    let ring = (vec3f(r) - vec3f(0.36, 0.345, 0.33)) * 60.0;
    light += 0.12 * exp(-ring * ring);

    // Reflections lie on the line from the light through the middle of the picture.
    for (var i = 0; i < 6; i++) {
        let k = f32(i);
        let middle = source * (0.5 - 0.38 * k);
        let radius = (0.03 + 0.05 * fract(k * 0.618 + 0.3)) * p.extent;
        let g = length(q - middle) / radius;
        let disc = (1.0 - smoothstep(0.85, 1.0, g)) * (0.35 + 0.65 * g * g);
        let hue = 0.5 + 0.5 * cos(6.2832 * (k * 0.21 + vec3f(0.0, 0.33, 0.67)));
        light += p.ghosts * 0.16 * disc * mix(tint, hue, 0.5);
    }
    // As with screen: bright places stay below white.
    return vec4f(1.0 - (1.0 - colour.rgb) * exp(-light * p.strength), colour.a);
}
