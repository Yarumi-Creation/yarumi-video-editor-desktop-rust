// @name Posterize
// @about Few flat steps of colour, with optional dark outlines
// @whole steps 2 16 4 Steps
// @param outline 0 1 0 Outlines
fn grey(c: vec4f) -> f32 {
    return dot(c.rgb, vec3f(0.2126, 0.7152, 0.0722));
}

fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let flat_colour = round(colour.rgb * (p.steps - 1.0)) / (p.steps - 1.0);
    let px = vec2f(1.5) / size;
    let across = grey(pick(uv + vec2f(px.x, 0.0))) - grey(pick(uv - vec2f(px.x, 0.0)));
    let down = grey(pick(uv + vec2f(0.0, px.y))) - grey(pick(uv - vec2f(0.0, px.y)));
    let edge = smoothstep(0.05, 0.25, length(vec2f(across, down))) * p.outline;
    return vec4f(flat_colour * (1.0 - edge), colour.a);
}
