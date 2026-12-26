// @name Ripple
// @about Rings running outwards, as on water
// @param height 0 0.1 0.015 Height
// @param rings 1 60 14 Rings
// @param speed -5 5 1 Speed
fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let aspect = vec2f(size.x / size.y, 1.0);
    let d = (uv - 0.5) * aspect;
    let r = length(d);
    let push = sin((r * p.rings - time * p.speed) * 6.2832) * p.height;
    return pick(uv + d / max(r, 0.001) * push / aspect);
}
