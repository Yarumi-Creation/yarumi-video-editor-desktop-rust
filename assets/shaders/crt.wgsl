// @name CRT screen
// @about Curved glass, scan lines and coloured stripes of an old television
// @param curve 0 0.5 0.12 Curve
// @param lines 60 1080 270 Scan lines
// @param strength 0 1 0.5 Line strength
// @param mask 0 1 0.35 Colour stripes
fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let d = uv - 0.5;
    let q = d * (1.0 + p.curve * dot(d, d) * 2.0) + 0.5;
    let inside = min(min(q.x, 1.0 - q.x), min(q.y, 1.0 - q.y));
    var c = pick(q);
    let line = 0.5 + 0.5 * cos(q.y * p.lines * 6.2832);
    c = vec4f(c.rgb * (1.0 - p.strength * line), c.a);
    let stripe = u32(uv.x * size.x) % 3u;
    var tint = vec3f(1.0 - p.mask);
    tint[stripe] = 1.0;
    // Brighter to make up for the light that lines and stripes take.
    let lift = 1.0 + 0.5 * p.strength + 0.6 * p.mask;
    return vec4f(c.rgb * tint * lift * smoothstep(0.0, 0.004, inside), c.a);
}
