// @name Directional blur
// @about Smears the picture along one direction, like a fast pan
// @param angle -180 180 0 Direction (degrees)
// @param length 0 0.5 0.08 Length
fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let a = radians(p.angle);
    let along = vec2f(cos(a) * size.y / size.x, sin(a)) * p.length;
    var sum = vec4f(0.0);
    for (var i = 0; i < 48; i++) {
        let c = pick(uv + along * ((f32(i) + 0.5) / 48.0 - 0.5));
        sum += vec4f(c.rgb * c.a, c.a);
    }
    return vec4f(sum.rgb / max(sum.a, 0.0001), sum.a / 48.0);
}
