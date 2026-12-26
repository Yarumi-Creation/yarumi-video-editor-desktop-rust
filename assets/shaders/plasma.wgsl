// @name Plasma
// @about Moving colours that cover the layer; put it on a solid
// @param scale 0.5 20 4 Fineness
// @param speed 0 5 0.6 Speed
// @param hue 0 1 0 Colour shift
fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let q = (uv - 0.5) * vec2f(size.x / size.y, 1.0) * p.scale;
    let t = time * p.speed;
    let v = sin(q.x + t) + sin(q.y * 1.3 - t * 0.7) + sin((q.x + q.y) * 0.8 + t * 1.1) + sin(length(q) * 1.7 - t);
    let rgb = 0.5 + 0.5 * cos(6.2832 * (v * 0.18 + p.hue + vec3f(0.0, 0.33, 0.67)));
    return vec4f(rgb, colour.a);
}
