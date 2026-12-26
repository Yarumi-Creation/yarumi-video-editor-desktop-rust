// @name Pixel sorting
// @about Sorts the pixels of bright stretches by brightness, so they smear into streaks
// @param above 0 1 0.35 Brighter than
// @param reach 0.01 0.12 0.08 Longest streak
// @whole down 0 1 0 Downwards
// @whole back 0 1 0 Darkest last
fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let along = select(vec2f(1.0, 0.0), vec2f(0.0, 1.0), p.down > 0.5);
    let here = floor(uv * size);
    let place = i32(dot(here, along));
    let line = dot(here, along.yx);
    // shortcut: at most 256 pixels are sorted at once, use a sorting pass over the whole line for longer streaks.
    let n = clamp(i32(p.reach * size.x), 2, 256);
    // Every line is cut into pieces at other places, or the cuts would show as edges.
    let cut = i32(fract(sin(line * 12.9898) * 43758.547) * f32(n));
    let me = (place + cut) % n;
    let begin = place - me;

    // Brightness, then place: no two keys are the same, so the sorted order is exact.
    // Four to a vector, as a pixel may take only 2,000 steps in loops.
    var keys: array<vec4i, 64>;
    var low = 0;
    var high = n;
    for (var i = 0; i < 256; i++) {
        if i >= n { break; }
        let at = begin + i;
        let c = pick((here + along * f32(at - place) + 0.5) / size);
        let bright = dot(c.rgb, vec3f(0.2126, 0.7152, 0.0722)) * c.a;
        keys[i / 4][i % 4] = i32(bright * 255.0) * 256 + i;
        if f32(at) < 0.0 || f32(at) >= dot(size, along) || bright < p.above {
            if i <= me { low = i + 1; }
            if i > me && high == n { high = i; }
        }
    }
    if low > me {
        return colour;
    }
    let wanted = select(me - low, high - 1 - me, p.back > 0.5);
    // The key that has `wanted` smaller ones in this stretch.
    var a = 0;
    var b = 65535;
    for (var step = 0; step < 16; step++) {
        let mid = (a + b + 1) / 2;
        var smaller = 0;
        for (var i = low / 4; i < 64; i++) {
            if i * 4 >= high { break; }
            let at = i * 4 + vec4i(0, 1, 2, 3);
            let counts = (at >= vec4i(low)) & (at < vec4i(high)) & (keys[i] < vec4i(mid));
            let ones = select(vec4i(0), vec4i(1), counts);
            smaller += ones.x + ones.y + ones.z + ones.w;
        }
        if smaller <= wanted { a = mid; } else { b = mid - 1; }
    }
    return pick((here + along * f32(begin + a % 256 - place) + 0.5) / size);
}
