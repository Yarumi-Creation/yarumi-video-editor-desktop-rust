// @name Zoom and spin blur
// @about Smears the picture away from a point, around it, or both
// @param zoom 0 1 0.2 Zoom
// @param spin 0 90 0 Spin (degrees)
// @param x 0 1 0.5 Middle across
// @param y 0 1 0.5 Middle down
fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let aspect = vec2f(size.x / size.y, 1.0);
    let middle = vec2f(p.x, p.y);
    let d = (uv - middle) * aspect;
    var sum = vec4f(0.0);
    for (var i = 0; i < 48; i++) {
        let t = (f32(i) + 0.5) / 48.0 - 0.5;
        let a = radians(p.spin) * t;
        let turned = vec2f(d.x * cos(a) - d.y * sin(a), d.x * sin(a) + d.y * cos(a));
        let c = pick(middle + turned * (1.0 + p.zoom * t) / aspect);
        sum += vec4f(c.rgb * c.a, c.a);
    }
    return vec4f(sum.rgb / max(sum.a, 0.0001), sum.a / 48.0);
}
