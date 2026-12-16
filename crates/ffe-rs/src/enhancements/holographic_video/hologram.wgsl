// The CD video projected as a hologram over the finished Modern frame.
// Output is premultiplied: colour with no alpha is light added to the page.

struct Projection {
    origin: vec2<f32>,  // the game picture's top left in the window, pixels
    size: vec2<f32>,    // its size, pixels
    clip: vec2<f32>,    // the clip's top left on the 320x200 page
    seconds: f32,
    remaining: f32,
    srgb: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
}

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var linear: sampler;
@group(0) @binding(2) var<uniform> projection: Projection;

const TINT = vec3<f32>(0.36, 0.80, 1.0);
const PAGE = vec2<f32>(320.0, 200.0);
const BEAM_FOOT = 157.0; // the row the projector sits on, just above the console

@vertex
fn fullscreen(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

fn hash(n: f32) -> f32 {
    return fract(sin(n * 12.9898) * 43758.5453);
}

// Mitchell-Netravali weights: smoother than bilinear without ringing.
fn weight(x: f32) -> f32 {
    let a = abs(x);
    if a < 1.0 {
        return (7.0 * a * a * a - 12.0 * a * a + 16.0 / 3.0) / 6.0;
    }
    if a < 2.0 {
        return (-7.0 / 3.0 * a * a * a + 12.0 * a * a - 20.0 * a + 32.0 / 3.0) / 6.0;
    }
    return 0.0;
}

fn enlarged(uv: vec2<f32>) -> vec4<f32> {
    if uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0 {
        return vec4<f32>(0.0);
    }
    let dims = vec2<i32>(textureDimensions(picture));
    let at = uv * vec2<f32>(dims) - 0.5;
    let base = vec2<i32>(floor(at));
    let part = fract(at);
    var sum = vec4<f32>(0.0);
    for (var j = -1; j <= 2; j++) {
        for (var i = -1; i <= 2; i++) {
            let texel = textureLoad(picture, clamp(base + vec2<i32>(i, j), vec2<i32>(0), dims - 1), 0);
            sum += texel * weight(f32(i) - part.x) * weight(f32(j) - part.y);
        }
    }
    return clamp(sum, vec4<f32>(0.0), vec4<f32>(1.0));
}

@fragment
fn project(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let page = (position.xy - projection.origin) / projection.size * PAGE;
    let dims = vec2<f32>(textureDimensions(picture));
    let box = page - projection.clip;
    // Nothing is drawn far from the clip or below the projector.
    if box.x < -8.0 || box.x > dims.x + 8.0 || box.y < -8.0 || page.y > BEAM_FOOT + 1.0 {
        discard;
    }
    let t = projection.seconds;
    if projection.remaining <= 0.0 {
        discard;
    }
    // Lose irregular strips of the signal while the clip plays out at full size.
    let shutdown = 1.0 - clamp(projection.remaining / 0.24, 0.0, 1.0);
    if shutdown > 0.0 {
        let tick = floor(t * 30.0);
        let row = floor(page.y / 1.5);
        let strip = floor((box.x + hash(row + tick) * 18.0) / 18.0);
        let signal = hash(row * 19.0 + strip * 83.0 + tick * 59.0);
        if signal < shutdown {
            discard;
        }
    }
    let presence = smoothstep(0.0, 0.45, t);
    let flicker = 0.94 + 0.06 * hash(floor(t * 24.0));

    var colour = vec3<f32>(0.0);
    var alpha = 0.0;

    // The picture unfolds upwards from its foot as it switches on.
    var uv = box / dims;
    uv.y = 1.0 - (1.0 - uv.y) / max(presence, 0.04);
    // Torn rows while switching, and now and then for a moment afterwards.
    let burst = step(0.965, hash(floor(t * 7.0) + 3.0)) * 0.3;
    let torn = (1.0 - presence) + burst;
    let band = floor(uv.y * 28.0);
    uv.x += (hash(band + floor(t * 30.0) * 57.0) - 0.5) * torn * 0.14;

    let split = vec2<f32>(0.45 / dims.x + torn * 0.015, 0.0);
    let middle = enlarged(uv);
    let red = enlarged(uv + split);
    let blue = enlarged(uv - split);
    if middle.a > 0.001 {
        let straight = vec3<f32>(red.r, middle.g, blue.b) / middle.a;
        let luma = dot(straight, vec3<f32>(0.299, 0.587, 0.114));
        var lit = mix(straight, TINT * (luma * 1.35 + 0.06), 0.32);
        // Scanlines drifting upwards, a size that survives any window.
        let period = max(3.0, projection.size.x / PAGE.x * 0.8);
        let line = 0.5 + 0.5 * cos(6.2831853 * (position.y / period + t * 2.5));
        lit *= mix(0.74, 1.12, line);
        // A brighter band sweeping up every few seconds.
        let sweep = smoothstep(0.9, 1.0, fract(uv.y + t * 0.23));
        lit += TINT * sweep * 0.16;
        // Soft sides for clips that fill their square.
        let side = smoothstep(0.0, 0.04, uv.x) * smoothstep(0.0, 0.04, 1.0 - uv.x)
            * smoothstep(0.0, 0.04, uv.y);
        // Dark parts are more see-through than bright ones.
        alpha = middle.a * mix(0.66, 0.95, smoothstep(0.02, 0.45, luma)) * side * flicker * presence;
        colour = clamp(lit, vec3<f32>(0.0), vec3<f32>(1.0)) * alpha;
    }

    // A halo round the figure.
    var around = 0.0;
    for (var i = 0; i < 12; i++) {
        let angle = f32(i) * 0.5235988;
        let reach = select(2.0, 4.5, i % 2 == 1);
        let tap = uv + vec2<f32>(cos(angle), sin(angle)) * reach / dims;
        if all(tap >= vec2<f32>(0.0)) && all(tap <= vec2<f32>(1.0)) {
            around += textureSampleLevel(picture, linear, tap, 0.0).a;
        }
    }
    let halo = max(around / 12.0 - middle.a * 0.8, 0.0) * presence * flicker;
    colour += TINT * halo * 0.3;

    // The beam from the projector up to the picture's foot.
    let foot = projection.clip.y + dims.y;
    if page.y > foot - 3.0 {
        let down = clamp((page.y - foot) / max(BEAM_FOOT - foot, 1.0), 0.0, 1.0);
        let half = mix(dims.x * 0.42, 7.0, down);
        let across = abs(box.x - dims.x * 0.5);
        let inside = 1.0 - smoothstep(half * 0.6, half, across);
        let rays = 0.8 + 0.2 * sin(box.x * 1.7 + sin(box.x * 0.43) * 3.0 + t * 4.0);
        let fade = smoothstep(foot - 3.0, foot, page.y);
        colour += TINT * inside * rays * fade * (0.11 + 0.24 * down * down) * presence * flicker;
    }
    let lens = vec2<f32>((box.x - dims.x * 0.5) / 9.0, (page.y - BEAM_FOOT + 1.0) / 1.4);
    colour += mix(TINT, vec3<f32>(1.0), 0.5) * max(1.0 - dot(lens, lens), 0.0) * 0.8
        * smoothstep(0.0, 0.15, t);

    if projection.srgb != 0u {
        // The page already holds display-space RGB; cancel the surface's encoding.
        colour = pow(colour, vec3<f32>(2.2));
    }
    return vec4<f32>(colour, alpha);
}
