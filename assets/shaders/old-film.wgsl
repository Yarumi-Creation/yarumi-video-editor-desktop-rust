// @name Old film
// @about Scratches, dust, flicker, an unsteady picture and faded colour
// @param damage 0 1 0.5 Scratches and dust
// @param flicker 0 1 0.3 Flicker
// @param shake 0 0.02 0.003 Unsteady picture
// @param fade 0 1 0.7 Faded colour
fn random(q: vec2f) -> f32 {
    return fract(sin(dot(q, vec2f(127.1, 311.7))) * 43758.547);
}

fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    // Everything changes 16 times a second, as such film did.
    let tick = floor(time * 16.0) % 1000.0;
    let jump = vec2f(random(vec2f(tick, 1.0)), random(vec2f(tick, 2.0))) - 0.5;
    let src = pick(uv + jump * p.shake);
    let grey = dot(src.rgb, vec3f(0.2126, 0.7152, 0.0722));
    var c = mix(src.rgb, vec3f(1.05, 0.92, 0.72) * grey, p.fade);
    c *= 1.0 - p.flicker * 0.5 * random(vec2f(tick, 3.0));
    let aspect = vec2f(size.x / size.y, 1.0);
    for (var i = 0; i < 6; i++) {
        let n = f32(i);
        // A scratch stays for half a second, a speck for one picture.
        let slow = floor(tick / 8.0) + n * 17.0;
        if random(vec2f(slow, 4.0)) < p.damage * 0.6 {
            let x = random(vec2f(slow, 5.0)) + (random(vec2f(tick, n)) - 0.5) * 0.004;
            c += 0.35 * smoothstep(0.0012, 0.0, abs(uv.x - x));
        }
        let quick = tick * 7.0 + n * 31.0;
        if random(vec2f(quick, 6.0)) < p.damage {
            let spot = vec2f(random(vec2f(quick, 7.0)), random(vec2f(quick, 8.0)));
            let r = 0.001 + 0.006 * random(vec2f(quick, 9.0));
            c *= smoothstep(r * 0.6, r, length((uv - spot) * aspect));
        }
    }
    let d = uv - 0.5;
    return vec4f(c * (1.0 - 0.8 * dot(d, d)), src.a);
}
