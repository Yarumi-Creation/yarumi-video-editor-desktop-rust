
@group(0) @binding(0) var<uniform> yr_u: array<vec4f, 6>;
@group(0) @binding(1) var yr_src: texture_2d<f32>;
@group(0) @binding(2) var yr_dst: texture_storage_2d<rgba8unorm, write>;

// What the code above can use: its parameters, the seconds since the clip began and the picture's size in pixels.
var<private> p: yr_Params;
var<private> time: f32;
var<private> size: vec2f;
var<private> yr_spent: u32;

fn yr_at(i: vec2i) -> vec4f {
    let c = textureLoad(yr_src, clamp(i, vec2i(0), vec2i(textureDimensions(yr_src)) - 1), 0);
    return vec4f(c.rgb * c.a, c.a);
}

// The picture at `uv` (0 to 1), smooth between pixels; beyond the borders their colour continues.
fn pick(uv: vec2f) -> vec4f {
    let q = clamp(uv, vec2f(-1.0), vec2f(2.0)) * vec2f(textureDimensions(yr_src)) - 0.5;
    let i = vec2i(floor(q));
    let f = q - floor(q);
    let top = mix(yr_at(i), yr_at(i + vec2i(1, 0)), f.x);
    let low = mix(yr_at(i + vec2i(0, 1)), yr_at(i + vec2i(1, 1)), f.x);
    let c = mix(top, low, f.y);
    return vec4f(c.rgb / max(c.a, 0.0001), c.a);
}

@compute @workgroup_size(8, 8)
fn yr_main(@builtin(global_invocation_id) yr_id: vec3u) {
    size = yr_u[0].xy;
    time = yr_u[0].z;
    if f32(yr_id.x) >= size.x || f32(yr_id.y) >= size.y {
        return;
    }
    // yr_load
    let uv = (vec2f(yr_id.xy) + 0.5) / size;
    textureStore(yr_dst, vec2i(yr_id.xy), clamp(effect(uv, pick(uv)), vec4f(0.0), vec4f(1.0)));
}
