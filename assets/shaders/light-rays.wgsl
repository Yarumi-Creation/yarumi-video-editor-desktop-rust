// @name Light rays
// @about Bright parts of the picture stream away from a point
// @param x 0 1 0.5 Point across
// @param y 0 1 0.2 Point down
// @param reach 0 1 0.6 Length
// @param above 0 1 0.6 Brighter than
// @param strength 0 4 1.2 Strength
fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let to = (vec2f(p.x, p.y) - uv) * p.reach;
    let start = fract(sin(dot(uv * size, vec2f(12.9898, 78.233))) * 43758.547);
    var light = vec3f(0.0);
    for (var i = 0; i < 40; i++) {
        let t = (f32(i) + start) / 40.0;
        let c = pick(uv + to * t);
        let bright = max(c.r, max(c.g, c.b));
        light += c.rgb * c.a * smoothstep(p.above, p.above + 0.2, bright) * (1.0 - t);
    }
    return vec4f(colour.rgb + light / 20.0 * p.strength, colour.a);
}
