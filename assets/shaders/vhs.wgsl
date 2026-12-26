// @name VHS tape
// @about Smeared colour, trembling lines, noise and a tracking band of an old video tape
// @param smear 0 0.05 0.012 Colour smear
// @param tremble 0 0.02 0.002 Trembling lines
// @param noise 0 1 0.15 Noise
// @param band 0 1 0.6 Tracking band
fn random(q: vec2f) -> f32 {
    return fract(sin(dot(q, vec2f(127.1, 311.7))) * 43758.547);
}

fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let tick = floor(time * 25.0) % 1000.0;
    let line = floor(uv.y * 240.0);
    // The band runs up the picture and tears its lines sideways.
    let away = abs(fract(uv.y + time * 0.12) - 0.5);
    let torn = smoothstep(0.06, 0.0, away) * p.band;
    let shift = (random(vec2f(line, tick)) - 0.5) * (p.tremble + torn * 0.06);
    let at = vec2f(uv.x + shift, uv.y);
    let sharp = pick(at);
    // Tape keeps brightness fine and colour coarse, a little late.
    var soft = vec3f(0.0);
    for (var i = 0; i < 12; i++) {
        soft += pick(at - vec2f(p.smear * f32(i) / 6.0 - p.smear * 0.5, 0.0)).rgb / 12.0;
    }
    let grey = vec3f(0.299, 0.587, 0.114);
    var c = soft + dot(sharp.rgb - soft, grey);
    let grain = random(vec2f(floor(uv.x * 320.0) + tick, line)) - 0.5;
    c += grain * (p.noise + torn * 0.8);
    return vec4f(c, sharp.a);
}
