// @name Wave
// @about Bends the picture in straight waves, like a flag
// @param height 0 0.2 0.02 Height
// @param waves 0.5 40 4 Waves
// @param angle -180 180 0 Direction (degrees)
// @param speed -5 5 0.5 Speed
fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let aspect = vec2f(size.x / size.y, 1.0);
    let along = vec2f(cos(radians(p.angle)), sin(radians(p.angle)));
    let push = sin((dot((uv - 0.5) * aspect, along) * p.waves - time * p.speed) * 6.2832) * p.height;
    return pick(uv + vec2f(-along.y, along.x) * push / aspect);
}
