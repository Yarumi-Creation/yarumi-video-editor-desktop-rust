// @name Swirl
// @about Turns the picture around its middle, most in the centre
// @param turns -3 3 0.5 Turns
// @param radius 0.05 1.5 0.5 Radius
fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let aspect = vec2f(size.x / size.y, 1.0);
    let d = (uv - 0.5) * aspect;
    let near = 1.0 - smoothstep(0.0, p.radius, length(d));
    let a = near * p.turns * 6.2832;
    let turned = vec2f(d.x * cos(a) - d.y * sin(a), d.x * sin(a) + d.y * cos(a));
    return pick(turned / aspect + 0.5);
}
