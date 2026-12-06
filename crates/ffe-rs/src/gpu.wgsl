// The GPU presenter's shader: one textured quad for the picture, filtered in the fragment stage.
//
// The picture is the game's 320x200 frame (or, for the xBRZ and Scale2x choices, that frame
// after the CPU upscaler) as a texture. The quad covers exactly the rectangle `display::fit_rect`
// gives, so the black bars, the pixel aspect and the mouse mapping are the CPU presenter's.
// Everything is done in the display's own (sRGB) values; nothing is converted to linear light.

struct Params {
    // x, y, width, height of the picture in surface pixels.
    dest: vec4<u32>,
    // texture width, texture height, scanline rows (the logical frame's 200), shader mode.
    tex: vec4<u32>,
    // scanline strength 0..1, surface is sRGB (1) or not (0), aperture mask 0..1, vignette 0..1
    // (the last three are set together by the CRT look).
    fx: vec4<f32>,
    // surface width, height.
    surface: vec4<f32>,
};

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var img: texture_2d<f32>;
@group(0) @binding(2) var smp: sampler;

const MODE_NEAREST: u32 = 0u;
const MODE_LINEAR: u32 = 1u;
const MODE_SHARP: u32 = 2u;
const MODE_BICUBIC: u32 = 3u;

@vertex
fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    var corner = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let c = corner[index];
    let origin = vec2<f32>(f32(p.dest.x), f32(p.dest.y));
    let size = vec2<f32>(f32(p.dest.z), f32(p.dest.w));
    let pixel = origin + c * size;
    let ndc = vec2<f32>(pixel.x / p.surface.x * 2.0 - 1.0, 1.0 - pixel.y / p.surface.y * 2.0);
    return vec4<f32>(ndc, 0.0, 1.0);
}

// The texel coordinate (in texels) a sharp-bilinear sample is taken at: each source pixel keeps
// a flat core and blends only across a one-output-pixel-wide edge, so a fractional scale stays
// crisp without shimmer. At a scale of 1 or less this is plain bilinear.
fn sharp_axis(pos: f32, scale: f32) -> f32 {
    let s = max(scale, 1.0);
    let whole = floor(pos);
    let d = fract(pos) - 0.5;
    let region = 0.5 - 0.5 / s;
    let f = (d - clamp(d, -region, region)) * s + 0.5;
    return whole + f;
}

fn texel(x: i32, y: i32) -> vec3<f32> {
    let size = vec2<i32>(i32(p.tex.x), i32(p.tex.y));
    let at = clamp(vec2<i32>(x, y), vec2<i32>(0, 0), size - vec2<i32>(1, 1));
    return textureLoad(img, at, 0).rgb;
}

// Catmull-Rom weights for the taps at -1, 0, 1 and 2 around a position `t` past tap 0.
fn catmull(t: f32) -> vec4<f32> {
    let t2 = t * t;
    let t3 = t2 * t;
    return vec4<f32>(
        -0.5 * t3 + t2 - 0.5 * t,
        1.5 * t3 - 2.5 * t2 + 1.0,
        -1.5 * t3 + 2.0 * t2 + 0.5 * t,
        0.5 * t3 - 0.5 * t2,
    );
}

fn bicubic(pos: vec2<f32>) -> vec3<f32> {
    let q = pos - vec2<f32>(0.5, 0.5);
    let base = floor(q);
    let t = q - base;
    let wx = catmull(t.x);
    let wy = catmull(t.y);
    let bx = i32(base.x);
    let by = i32(base.y);
    var sum = vec3<f32>(0.0);
    for (var j = 0; j < 4; j = j + 1) {
        var row = vec3<f32>(0.0);
        for (var i = 0; i < 4; i = i + 1) {
            row = row + texel(bx - 1 + i, by - 1 + j) * wx[i];
        }
        sum = sum + row * wy[j];
    }
    return clamp(sum, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

@fragment
fn fs(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let dx = u32(frag.x) - p.dest.x;
    let dy = u32(frag.y) - p.dest.y;
    let dest_size = vec2<f32>(f32(p.dest.z), f32(p.dest.w));
    let tex_size = vec2<f32>(f32(p.tex.x), f32(p.tex.y));
    // Where this output pixel's centre falls in the picture, 0..1.
    let uv = (vec2<f32>(f32(dx), f32(dy)) + vec2<f32>(0.5, 0.5)) / dest_size;
    let pos = uv * tex_size;
    let scale = dest_size / tex_size;
    let mode = p.tex.w;

    var col = vec3<f32>(0.0);
    if (mode == MODE_NEAREST) {
        // The CPU scaler's own integer mapping, so the two agree to the bit.
        let sx = (dx * p.tex.x) / p.dest.z;
        let sy = (dy * p.tex.y) / p.dest.w;
        col = textureLoad(img, vec2<i32>(i32(sx), i32(sy)), 0).rgb;
    } else if (mode == MODE_LINEAR) {
        col = textureSampleLevel(img, smp, uv, 0.0).rgb;
    } else if (mode == MODE_BICUBIC) {
        col = bicubic(pos);
    } else {
        let at = vec2<f32>(sharp_axis(pos.x, scale.x), sharp_axis(pos.y, scale.y)) / tex_size;
        col = textureSampleLevel(img, smp, at, 0.0).rgb;
    }

    // Scanlines: a beam per logical row that fattens with the row's brightness.
    let strength = p.fx.x;
    if (strength > 0.0) {
        let lines = f32(p.tex.z);
        let d = fract(uv.y * lines) - 0.5;
        let lum = dot(col, vec3<f32>(0.299, 0.587, 0.114));
        let sigma = mix(0.22, 0.40, lum);
        let beam = exp(-(d * d) / (2.0 * sigma * sigma));
        col = col * mix(1.0, beam, strength) * mix(1.0, 1.3, strength);
    }

    // The CRT look also has an aperture-grille mask and a gentle vignette. Neither bends the
    // picture, so the mouse still lines up with what it points at.
    if (p.fx.z > 0.0 || p.fx.w > 0.0) {
        let m = dx % 3u;
        let triad = vec3<f32>(f32(m == 0u), f32(m == 1u), f32(m == 2u));
        let mask = vec3<f32>(1.0 - p.fx.z) + triad * (p.fx.z * 3.0);
        col = col * mask;
        let c = uv * 2.0 - vec2<f32>(1.0, 1.0);
        col = col * (1.0 - p.fx.w * dot(c, c));
    }

    col = clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
    if (p.fx.y > 0.5) {
        col = srgb_to_linear(col);
    }
    return vec4<f32>(col, 1.0);
}
