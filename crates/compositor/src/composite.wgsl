// Draws one layer: a full-screen triangle whose fragments inverse-map into the layer's transformed
// rectangle (same maths as the CPU path in lib.rs::draw) and sample its texture bilinearly.

struct Shape {
    a: vec4f,   // centre (uv) and half size (uv)
    b: vec4f,   // kind (0 none, 1 rectangle, 2 ellipse, 3 freeform), feather (share of height), invert + 2 x what it
                // does (0 add, 1 subtract, 2 intersect), points
    poly: array<vec4f, 48>, // freeform outline points in the mask box (0..1), two per vec4 (Outline::MAX_POLYGON)
};

struct Light {
    at: vec4f,     // place, kind (0 ambient, 1 point, 2 sun, 3 spot)
    to: vec4f,     // the way it shines, reach (0 = no end)
    colour: vec4f,
    cone: vec4f,   // cosines where a spot starts to fade and where it ends
};

// Same maths as space.rs::Lit::at.
fn lit(uv: vec2f) -> vec3f {
    let p = layer.corner.xyz + layer.across.xyz * uv.x + layer.down.xyz * uv.y;
    let n = layer.normal.xyz;
    var sum = vec3f(0.0);
    for (var i = 0; i < i32(layer.corner.w); i++) {
        let l = layer.lights[i];
        let to_light = l.at.xyz - p;
        let far = max(length(to_light), 1e-3);
        let ray = to_light / far;
        var fade = 1.0;
        if (l.to.w > 0.0) {
            fade = pow(max(1.0 - far / l.to.w, 0.0), 2.0);
        }
        var k = 1.0;
        if (l.at.w > 2.5) {
            let t = clamp((-dot(ray, l.to.xyz) - l.cone.y) / max(l.cone.x - l.cone.y, 1e-4), 0.0, 1.0);
            k = max(dot(ray, n), 0.0) * fade * t * t * (3.0 - 2.0 * t);
        } else if (l.at.w > 1.5) {
            k = max(-dot(l.to.xyz, n), 0.0);
        } else if (l.at.w > 0.5) {
            k = max(dot(ray, n), 0.0) * fade;
        }
        sum += l.colour.rgb * k;
    }
    return sum;
}

struct Layer {
    center: vec2f,   // canvas pixels
    size: vec2f,     // fitted size × scale, canvas pixels
    rot: vec2f,      // (sin, cos) of the clockwise rotation
    opacity: f32,
    soft: f32,       // wipe edge feather (1 with no wipe)
    grade: vec4f,    // brightness, contrast, saturation, wipe mode (0 edge, 1 iris, 2 clock)
    wipe: vec4f,     // a, b, c, progress (same maths as Wipe::coverage)
    pin: array<vec4f, 3>, // corner pin: canvas (0..1) to picture, row by row; pin[0].w > 0 when there is one
    corner: vec4f,   // top left corner in space, number of lights
    across: vec4f,   // along the top edge
    down: vec4f,     // along the left edge
    normal: vec4f,   // out of the side seen
    lights: array<Light, 8>, // space::MAX_LIGHTS
    masks: array<Shape, 8>, // MaskStack::MAX; the first of kind 0 ends the list
};

fn corner(m: i32, i: i32) -> vec2f {
    let v = layer.masks[m].poly[i / 2];
    let p = select(v.xy, v.zw, i % 2 == 1);
    let hs = layer.masks[m].a.zw;
    return (layer.masks[m].a.xy - hs + p * 2.0 * hs) * layer.size;
}

@group(0) @binding(0) var<uniform> layer: Layer;
@group(0) @binding(1) var tex: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(p * 2.0 - 1.0, 0.0, 1.0);
}

// Screen and Add: the colour already multiplied by its coverage.
@fragment
fn fs_light(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let c = shade(pos);
    return vec4f(c.rgb * c.a, c.a);
}

// Multiply: white where the layer does not cover.
@fragment
fn fs_multiply(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let c = shade(pos);
    return vec4f(mix(vec3f(1.0), c.rgb, c.a), c.a);
}

@fragment
fn fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    return shade(pos);
}

// First half of an adjustment on a transparent canvas: fades the canvas by the layer's coverage.
@fragment
fn fs_fade(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    shade(pos);
    return vec4f(0.0, 0.0, 0.0, covered);
}

// Opacity x wipe x mask of the last `shade`, without the picture's own alpha.
var<private> covered: f32;

fn shade(pos: vec4f) -> vec4f {
    // pos.xy is the pixel centre in framebuffer space (origin top-left, y down).
    let d = pos.xy - layer.center;
    let lx = d.x * layer.rot.y + d.y * layer.rot.x;
    let ly = -d.x * layer.rot.x + d.y * layer.rot.y;
    var uv = vec2f(lx / layer.size.x + 0.5, ly / layer.size.y + 0.5);
    if (layer.pin[0].w > 0.5) {
        // The centre of an unmoved layer is the middle of the canvas.
        let p = vec3f(pos.xy / (layer.center * 2.0), 1.0);
        let s = dot(layer.pin[2].xyz, p);
        if (s <= 0.0) {
            discard;
        }
        uv = vec2f(dot(layer.pin[0].xyz, p), dot(layer.pin[1].xyz, p)) / s;
    }
    if (uv.x < 0.0 || uv.x >= 1.0 || uv.y < 0.0 || uv.y >= 1.0) {
        discard;
    }
    let c = textureSampleLevel(tex, samp, uv, 0.0);
    let g = layer.grade;
    let v = (c.rgb - 0.5) * g.y + 0.5 + g.x;
    let l = dot(v, vec3f(0.2126, 0.7152, 0.0722));
    var rgb = clamp(vec3f(l) + (v - vec3f(l)) * g.z, vec3f(0.0), vec3f(1.0));
    if (layer.corner.w > 0.5) {
        rgb = min(rgb * lit(uv), vec3f(1.0));
    }
    var s: f32;
    if (g.w < 0.5) {
        s = dot(pos.xy, layer.wipe.xy) + layer.wipe.z;
    } else if (g.w < 1.5) {
        s = length(pos.xy - layer.wipe.xy) * layer.wipe.z;
    } else if (g.w < 2.5) {
        let dc = pos.xy - layer.wipe.xy;
        s = fract(atan2(dc.x, -dc.y) / 6.2831853 + 1.0);
    } else {
        let k = layer.wipe.xy;
        let d = select(vec2f(0.0), abs(pos.xy * k - 1.0), k > vec2f(0.0));
        s = max(d.x, d.y);
    }
    let cov = clamp((layer.wipe.w * (1.0 + layer.soft) - s) / layer.soft, 0.0, 1.0);
    // Same maths as lib.rs::masks_coverage.
    var masked = 1.0;
    for (var k = 0; k < 8 && layer.masks[k].b.x > 0.5; k++) {
        let ma = layer.masks[k].a;
        let mb = layer.masks[k].b;
        let dd = abs(uv - ma.xy);
        let hs = ma.zw;
        var d: f32;
        if (mb.x < 1.5) {
            d = min((hs.x - dd.x) * layer.size.x, (hs.y - dd.y) * layer.size.y);
        } else if (mb.x > 2.5) {
            // Signed distance to the polygon in pixels (even-odd inside test).
            let q = uv * layer.size;
            let n = i32(mb.w);
            var dmin = 1e9;
            var inside = false;
            for (var i = 0; i < n; i++) {
                let a = corner(k, i);
                let b = corner(k, (i + 1) % n);
                let e = b - a;
                let t = clamp(dot(q - a, e) / max(dot(e, e), 1e-12), 0.0, 1.0);
                dmin = min(dmin, length(q - a - e * t));
                if ((a.y > q.y) != (b.y > q.y) && q.x < a.x + (q.y - a.y) / (b.y - a.y) * e.x) {
                    inside = !inside;
                }
            }
            d = select(-dmin, dmin, inside);
        } else {
            let r = length(dd / max(hs, vec2f(1e-6)));
            d = (1.0 - r) * min(hs.x * layer.size.x, hs.y * layer.size.y);
        }
        let f = max(mb.y * layer.size.y, 1e-3);
        var mc = clamp(d / f + 0.5, 0.0, 1.0);
        if (i32(mb.z) % 2 == 1) {
            mc = 1.0 - mc;
        }
        if (k == 0) {
            masked = mc;
        } else if (mb.z < 1.5) {
            masked = masked + mc - masked * mc;
        } else if (mb.z < 3.5) {
            masked *= 1.0 - mc;
        } else {
            masked *= mc;
        }
    }
    covered = layer.opacity * cov * masked;
    return vec4f(rgb, c.a * covered);
}
