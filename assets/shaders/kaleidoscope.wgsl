// @name Kaleidoscope
// @about Mirrors one slice of the picture all the way around
// @whole slices 2 24 6 Slices
// @param angle -360 360 0 Angle
fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let aspect = vec2f(size.x / size.y, 1.0);
    let d = (uv - 0.5) * aspect;
    let slice = 6.2832 / p.slices;
    let turn = atan2(d.y, d.x) + radians(p.angle);
    let a = abs(turn - slice * floor(turn / slice + 0.5));
    // Folded back at the borders instead of smearing them.
    let q = vec2f(cos(a), sin(a)) * length(d) / aspect + 0.5;
    return pick(1.0 - abs(1.0 - abs(q)));
}
