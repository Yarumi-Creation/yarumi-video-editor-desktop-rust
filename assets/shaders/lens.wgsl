// @name Lens distortion
// @about Barrel (above 0) or pincushion (below 0), with colour fringes towards the edges
// @param bend -1 1 0.3 Bend
// @param fringe 0 0.1 0.01 Colour fringe
// @param zoom 0.5 2 1 Zoom
fn bent(uv: vec2f, bend: f32) -> vec2f {
    let d = (uv - 0.5) / p.zoom;
    return d * (1.0 + bend * dot(d, d) * 2.0) + 0.5;
}

fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let g = pick(bent(uv, p.bend));
    let r = pick(bent(uv, p.bend + p.fringe * 4.0));
    let b = pick(bent(uv, p.bend - p.fringe * 4.0));
    return vec4f(r.r, g.g, b.b, g.a);
}
