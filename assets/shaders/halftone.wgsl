// @name Halftone
// @about Black dots on paper, larger where the picture is darker
// @param dot 2 60 10 Dot size
// @param angle -90 90 30 Angle
// @param colour 0 1 0 Keep colour
fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    // `dot` is in pixels of a picture 1080 high.
    let cell = max(p.dot * size.y / 1080.0, 1.0);
    let a = radians(p.angle);
    let turn = mat2x2f(cos(a), sin(a), -sin(a), cos(a));
    let q = turn * (uv * size) / cell;
    let middle = floor(q) + 0.5;
    let c = pick(transpose(turn) * middle * cell / size);
    let dark = 1.0 - dot(c.rgb, vec3f(0.2126, 0.7152, 0.0722));
    let ink = 1.0 - smoothstep(-0.7, 0.7, (length(q - middle) - sqrt(dark) * 0.72) * cell);
    let plain = mix(vec3f(1.0), vec3f(0.0), ink);
    let tinted = mix(vec3f(1.0), c.rgb, ink);
    return vec4f(mix(plain, tinted, p.colour), colour.a);
}
