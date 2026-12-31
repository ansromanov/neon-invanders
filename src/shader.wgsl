struct Globals {
    // Target width and height in pixels, pixels per world unit, time in seconds.
    view: vec4f,
    // Camera shake in world units, hit flash 0..1, beat 0..1.
    fx: vec4f,
    // Palette color of the current theme, player position -1..1 for parallax.
    tint: vec4f,
    // 1 when the surface does the sRGB encoding itself.
    misc: vec4f,
    // Shockwaves: world position, age in seconds, strength.
    shocks: array<vec4f, 4>,
}

@group(0) @binding(0) var<uniform> g: Globals;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var smp: sampler;
@group(1) @binding(2) var bloom: texture_2d<f32>;

const CENTER = vec2f(640.0, 360.0);

struct Full {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
}

@vertex
fn full(@builtin(vertex_index) i: u32) -> Full {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Full(vec4f(uv * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0), uv);
}

// ---------------------------------------------------------------- background

fn hash(p: vec2f) -> f32 {
    var q = fract(p * vec2f(0.1031, 0.1030));
    q += dot(q, q.yx + 33.33);
    return fract((q.x + q.y) * q.x);
}

fn noise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(hash(i), hash(i + vec2f(1.0, 0.0)), u.x),
        mix(hash(i + vec2f(0.0, 1.0)), hash(i + vec2f(1.0, 1.0)), u.x),
        u.y,
    );
}

fn fbm(p: vec2f) -> f32 {
    return noise(p) * 0.5 + noise(p * 2.1 + 7.0) * 0.25 + noise(p * 4.3 + 3.0) * 0.125
        + noise(p * 8.7 + 11.0) * 0.0625;
}

fn stars(w: vec2f, cell: f32, speed: f32, density: f32) -> vec3f {
    let p = vec2f(w.x - g.tint.w * speed * 1.5, w.y - g.view.w * speed) / cell;
    let id = floor(p);
    let h = hash(id + cell);
    if h > density { return vec3f(0.0); }
    let at = vec2f(hash(id + 17.0), hash(id + 31.0)) * 0.6 + 0.2;
    let d = (fract(p) - at) * cell;
    let size = 0.7 + 1.1 * hash(id + 5.0);
    let twinkle = 0.65 + 0.35 * sin(g.view.w * (1.0 + 3.0 * hash(id + 9.0)) + h * 90.0);
    let core = exp(-dot(d, d) / (size * size));
    // The biggest stars get a four-pointed flare.
    let flare = step(1.6, size) * 0.5
        * (exp(-abs(d.x) * 0.25 - abs(d.y) * 2.5) + exp(-abs(d.y) * 0.25 - abs(d.x) * 2.5));
    let color = mix(vec3f(0.45, 0.65, 1.0), vec3f(1.0, 0.55, 0.9), hash(id + 3.0));
    return color * (core + flare) * twinkle;
}

fn planet(w: vec2f) -> vec4f {
    let p = (w - vec2f(1040.0 - g.tint.w * 6.0, 190.0)) / 82.0;
    let r2 = dot(p, p);
    var out = vec4f(0.0);
    if r2 < 1.0 {
        let n = vec3f(p, sqrt(1.0 - r2));
        let light = max(dot(n, normalize(vec3f(-0.7, -0.5, 0.35))), 0.0);
        let bands = 0.6 + 0.4 * noise(vec2f(p.x * 1.2 + p.y * 1.5, (p.y - p.x * 0.35) * 9.0));
        let rim = pow(1.0 - n.z, 3.0) * 0.35;
        out = vec4f(vec3f(0.16, 0.05, 0.36) * light * bands + vec3f(0.22, 0.08, 0.5) * rim * light, 1.0);
    }
    // Ring: an ellipse in the tilted frame, hidden where it goes behind the planet.
    let q = vec2f(p.x * 0.94 - p.y * 0.34, (p.x * 0.34 + p.y * 0.94) * 4.2);
    let d = length(q);
    let band = smoothstep(1.35, 1.4, d) * (1.0 - smoothstep(1.98, 2.05, d)) * (0.45 + 0.55 * noise(vec2f(d * 26.0, 1.0)));
    if q.y > 0.0 || r2 > 1.0 {
        out = mix(out, vec4f(vec3f(0.2, 0.07, 0.34) * 0.8, 1.0), band * 0.75);
    }
    return out;
}

@fragment
fn background(in: Full) -> @location(0) vec4f {
    let w = (in.pos.xy - g.view.xy * 0.5) / g.view.z + CENTER - g.fx.xy * 0.4;
    let time = g.view.w;
    let beat = g.fx.w;
    let tint = g.tint.rgb;
    let horizon = 500.0;

    // Perspective floor, `z` is the distance along it. Browsers reject `fwidth` inside an
    // `if` that depends on the pixel, so this part comes before it.
    let z = 60.0 / (max(w.y - horizon, 0.0) + 1.5);
    let x = (w.x - 640.0 - g.tint.w * 10.0) * z / 60.0;
    let p = vec2f(x * 1.1, z * 1.6 + time * 0.55);
    let width = max(fwidth(p), vec2f(1e-4));

    if w.y > horizon {
        let line = abs(fract(p - 0.5) - 0.5) / width;
        // Fade the lines where they get denser than the pixels.
        let near = clamp(1.0 - width * 1.6, vec2f(0.0), vec2f(1.0));
        let lines = clamp(1.4 - line, vec2f(0.0), vec2f(1.0)) * near;
        let halo = exp(-abs(fract(p - 0.5) - 0.5) * 14.0) * near;
        let depth = exp(-z * 0.05);
        var color = tint * (max(lines.x, lines.y) * 0.34 + max(halo.x, halo.y) * 0.05) * (1.0 + beat * 0.9) * depth;
        // Reflection of the sun and the glow over the horizon.
        let away = abs(w.x - 640.0) / 210.0;
        color += tint * exp(-away * away) * exp(-(w.y - horizon) * 0.016) * 0.16;
        color += tint * exp(-(w.y - horizon) * 0.14) * 0.35;
        return vec4f(color * 0.55 + vec3f(0.003, 0.001, 0.010), 1.0);
    }

    let up = (horizon - w.y) / horizon;
    var color = mix(vec3f(0.018, 0.004, 0.045), vec3f(0.002, 0.002, 0.010), clamp(up * 1.3, 0.0, 1.0));

    let drift = w * 0.0042 + vec2f(-g.tint.w * 0.02, -time * 0.008);
    let cloud = fbm(drift + fbm(drift * 1.7) * 1.4);
    color += mix(vec3f(0.02, 0.03, 0.13), tint * 0.12, noise(drift * 0.8 + 4.0)) * pow(cloud, 3.0) * 2.4;
    color += stars(w, 46.0, 3.0, 0.42) * 0.35;
    color += stars(w, 90.0, 7.0, 0.45) * 0.7;
    color += stars(w, 170.0, 14.0, 0.40) * 1.1;

    let ball = planet(w);
    color = mix(color, ball.rgb, ball.a);

    // The sun sinks into the horizon, cut by stripes that slide down.
    let s = w - vec2f(640.0 - g.tint.w * 4.0, 400.0);
    let r = length(s);
    let radius = 150.0 + beat * 3.0;
    let t = clamp((s.y + radius) / (radius + 100.0), 0.0, 1.0);
    let stripe = fract((s.y - time * 7.0) / 25.0);
    let gap = smoothstep(0.35, 1.0, t) * 0.55;
    let bars = smoothstep(gap - 0.03, gap + 0.03, stripe);
    let disk = (1.0 - smoothstep(radius - 0.8, radius + 0.8, r)) * bars;
    let sun = mix(vec3f(0.09, 0.02, 0.24), tint * 0.62 + vec3f(0.12, 0.03, 0.0), t * t);
    color = mix(color, sun * (1.0 + beat * 0.25), disk * 0.92);
    color += tint * exp(-max(r - radius, 0.0) * 0.022) * 0.05 * (1.0 + beat);
    color += tint * exp(-(horizon - w.y) * 0.05) * 0.18;
    // Kept dim: shots must stand out even in front of the sun.
    return vec4f(color * 0.36, 1.0);
}

// ------------------------------------------------------------------- shapes

struct Shape {
    @builtin(position) pos: vec4f,
    @location(0) local: vec2f,
    @location(1) @interpolate(flat) half: vec2f,
    @location(2) @interpolate(flat) style: vec3f,
    @location(3) @interpolate(flat) color: vec4f,
}

@vertex
fn shape_vs(
    @builtin(vertex_index) i: u32,
    @location(0) rect: vec4f,
    @location(1) style: vec4f,
    @location(2) color: vec4f,
    @location(3) soft: f32,
) -> Shape {
    let corner = vec2f(f32(i & 1u), f32(i >> 1u)) * 2.0 - 1.0;
    let local = corner * (rect.zw + soft + 1.5 / g.view.z);
    let turned = vec2f(local.x * style.x - local.y * style.y, local.x * style.y + local.y * style.x);
    let px = (rect.xy + turned + g.fx.xy - CENTER) * g.view.z;
    return Shape(vec4f(px / (g.view.xy * 0.5) * vec2f(1.0, -1.0), 0.0, 1.0), local, rect.zw, vec3f(style.zw, soft), color);
}

// Rounded box; also circles, capsules, rings and glows. Colors are premultiplied, so
// zero alpha means additive blending.
@fragment
fn shape_fs(in: Shape) -> @location(0) vec4f {
    let radius = in.style.x;
    let stroke = in.style.y;
    let soft = in.style.z;
    let q = abs(in.local) - in.half + radius;
    var d = min(max(q.x, q.y), 0.0) + length(max(q, vec2f(0.0))) - radius;
    if stroke > 0.0 { d = abs(d + stroke * 0.5) - stroke * 0.5; }
    var cover = clamp(0.5 - d * g.view.z, 0.0, 1.0);
    if soft > 0.0 {
        let t = clamp(1.0 - d / soft, 0.0, 1.0);
        cover = t * t;
    }
    return in.color * cover;
}

// --------------------------------------------------------------------- post

// 13-tap filter: wide enough that small bright cells do not flicker as they move.
@fragment
fn down(in: Full) -> @location(0) vec4f {
    let t = 1.0 / vec2f(textureDimensions(tex));
    let at = in.uv;
    var c = textureSample(tex, smp, at).rgb * 0.125;
    for (var i = 0; i < 4; i++) {
        let s = vec2f(f32(i & 1), f32(i >> 1)) * 2.0 - 1.0;
        c += textureSample(tex, smp, at + s * t).rgb * 0.125;
        c += textureSample(tex, smp, at + s * t * 2.0).rgb * 0.03125;
    }
    c += textureSample(tex, smp, at + vec2f(2.0, 0.0) * t).rgb * 0.0625;
    c += textureSample(tex, smp, at - vec2f(2.0, 0.0) * t).rgb * 0.0625;
    c += textureSample(tex, smp, at + vec2f(0.0, 2.0) * t).rgb * 0.0625;
    c += textureSample(tex, smp, at - vec2f(0.0, 2.0) * t).rgb * 0.0625;
    return vec4f(min(c, vec3f(40.0)), 1.0);
}

@fragment
fn up(in: Full) -> @location(0) vec4f {
    let t = 1.0 / vec2f(textureDimensions(tex));
    var c = vec3f(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let weight = f32((2 - abs(x)) * (2 - abs(y))) / 16.0;
            c += textureSample(tex, smp, in.uv + vec2f(f32(x), f32(y)) * t).rgb * weight;
        }
    }
    return vec4f(c, 1.0);
}

fn filmic(x: vec3f) -> vec3f {
    return clamp(x * (2.51 * x + 0.03) / (x * (2.43 * x + 0.59) + 0.14), vec3f(0.0), vec3f(1.0));
}

@fragment
fn compose(in: Full) -> @location(0) vec4f {
    let world = (in.pos.xy - g.view.xy * 0.5) / g.view.z + CENTER;
    let to_uv = g.view.z / g.view.xy;

    var bend = vec2f(0.0);
    for (var i = 0; i < 4; i++) {
        let s = g.shocks[i];
        if s.w > 0.0 {
            let d = world - s.xy;
            let r = length(d) + 0.001;
            let ring = (r - s.z * 620.0) / 34.0;
            bend += d / r * exp(-ring * ring) * s.w * exp(-s.z * 4.0);
        }
    }
    let uv = in.uv - bend * to_uv;

    // Lens: colors separate toward the edges, more so after a hit.
    let side = in.uv - 0.5;
    let split = side * dot(side, side) * (0.006 + g.fx.z * 0.05) + bend * to_uv * 0.12;
    var c = vec3f(
        textureSampleLevel(tex, smp, uv + split, 0.0).r,
        textureSampleLevel(tex, smp, uv, 0.0).g,
        textureSampleLevel(tex, smp, uv - split, 0.0).b,
    );
    c += textureSampleLevel(bloom, smp, uv, 0.0).rgb * 0.16;
    c += vec3f(0.55, 0.0, 0.08) * g.fx.z * smoothstep(0.1, 0.55, dot(side, side)) * 1.5;
    c *= 1.0 - dot(side, side) * 0.7;
    c = filmic(c * 0.9);

    let encoded = select(1.055 * pow(c, vec3f(1.0 / 2.4)) - 0.055, c * 12.92, c < vec3f(0.0031308));
    // Dither: dark gradients would show bands in 8 bits.
    let grain = (hash(in.pos.xy + fract(g.view.w) * 61.0) - 0.5) / 255.0;
    return vec4f(select(encoded, c, g.misc.x > 0.5) + grain, 1.0);
}
