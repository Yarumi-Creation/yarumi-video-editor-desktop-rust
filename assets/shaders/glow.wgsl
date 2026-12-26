// @name Glow
// @about Light spreads from the bright parts of the picture
// @param above 0 1 0.6 Brighter than
// @param radius 0 0.2 0.05 Radius
// @param strength 0 4 1 Strength
fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let aspect = vec2f(size.y / size.x, 1.0);
    // A new angle for every pixel turns the bands between samples into fine grain.
    let start = fract(sin(dot(uv * size, vec2f(12.9898, 78.233))) * 43758.547) * 6.2832;
    var light = vec3f(0.0);
    var total = 0.0;
    for (var i = 0; i < 48; i++) {
        let r = sqrt((f32(i) + 0.5) / 48.0);
        let a = start + f32(i) * 2.399963;
        let c = pick(uv + vec2f(cos(a), sin(a)) * r * p.radius * aspect);
        let weight = 1.0 - 0.8 * r;
        let bright = max(c.r, max(c.g, c.b));
        light += c.rgb * c.a * smoothstep(p.above, p.above + 0.2, bright) * weight;
        total += weight;
    }
    return vec4f(colour.rgb + light / total * p.strength, colour.a);
}
