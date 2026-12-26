// @name Lens blur
// @about Out of focus like through a camera: bright spots open into discs or polygons
// @param radius 0 0.1 0.02 Radius
// @whole blades 0 9 0 Blades (below 3: round)
// @param highlights 0 10 3 Highlights
fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let aspect = vec2f(size.y / size.x, 1.0);
    let part = 6.2832 / max(p.blades, 1.0);
    var sum = vec4f(0.0);
    var total = 0.0;
    for (var i = 0; i < 128; i++) {
        let a = f32(i) * 2.399963;
        var r = sqrt((f32(i) + 0.5) / 128.0);
        if p.blades >= 3.0 {
            r *= cos(part / 2.0) / cos(a - part * floor(a / part) - part / 2.0);
        }
        let c = pick(uv + vec2f(cos(a), sin(a)) * r * p.radius * aspect);
        let bright = max(c.r, max(c.g, c.b));
        let weight = 1.0 + p.highlights * pow(bright, 8.0) * c.a;
        sum += vec4f(c.rgb * c.a, c.a) * weight;
        total += weight;
    }
    return vec4f(sum.rgb / max(sum.a, 0.0001), sum.a / total);
}
