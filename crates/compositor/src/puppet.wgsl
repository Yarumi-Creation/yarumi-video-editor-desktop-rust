// The triangles of a bent picture: the WGSL version of puppet.rs (`draw`). Colours are multiplied by alpha.

struct Out {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
}

@group(0) @binding(0) var flat_picture: texture_2d<f32>;
@group(0) @binding(1) var smooth_sampler: sampler;

@vertex
fn vs(@location(0) at: vec2f, @location(1) uv: vec2f) -> Out {
    var o: Out;
    o.pos = vec4f(at.x * 2.0 - 1.0, 1.0 - at.y * 2.0, 0.0, 1.0);
    o.uv = uv;
    return o;
}

@fragment
fn fs(in: Out) -> @location(0) vec4f {
    return textureSampleLevel(flat_picture, smooth_sampler, in.uv, 0.0);
}
