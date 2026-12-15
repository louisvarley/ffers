struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn fullscreen(@builtin(vertex_index) index: u32) -> VertexOut {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return VertexOut(vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0), uv);
}

@group(0) @binding(0) var logical: texture_2d<f32>;

@fragment
fn upscale(in: VertexOut) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(logical));
    let pixel = vec2<i32>(in.position.xy);
    let at = pixel / 2;
    let p = textureLoad(logical, at, 0).rgb;
    let a = textureLoad(logical, max(at - vec2<i32>(0, 1), vec2<i32>(0)), 0).rgb;
    let b = textureLoad(logical, min(at + vec2<i32>(1, 0), size - 1), 0).rgb;
    let c = textureLoad(logical, max(at - vec2<i32>(1, 0), vec2<i32>(0)), 0).rgb;
    let d = textureLoad(logical, min(at + vec2<i32>(0, 1), size - 1), 0).rgb;
    let vertical = select(a, d, pixel.y % 2 == 1);
    let horizontal = select(c, b, pixel.x % 2 == 1);
    let edge = any(a != d) && any(c != b) && all(vertical == horizontal);
    return vec4<f32>(select(p, vertical, edge), 1.0);
}

struct Composition {
    origin: vec2<u32>,
    size: vec2<u32>,
    world: vec2<u32>, // rendered rows, logical rows
    cabin: vec2<u32>, // fitted start and end rows
    console: vec2<u32>,
    srgb: u32,
    layers: u32, // straight-alpha preview (1), intro title (2)
}

@group(0) @binding(1) var scaled: texture_2d<f32>;
@group(0) @binding(2) var scene: texture_2d<f32>;
@group(0) @binding(3) var overlay: texture_2d<f32>;
@group(0) @binding(4) var cabin: texture_2d<f32>;
@group(0) @binding(5) var console: texture_2d<f32>;
@group(0) @binding(6) var linear: sampler;
@group(0) @binding(7) var<uniform> composition: Composition;
@group(0) @binding(8) var banner: texture_2d<f32>;

fn flags(at: vec2<i32>) -> u32 {
    return u32(round(textureLoad(logical, at, 0).a * 255.0));
}

fn mask(at: vec2<i32>, bit: u32) -> f32 {
    let limit = vec2<i32>(textureDimensions(logical)) - 1;
    return f32((flags(clamp(at, vec2<i32>(0), limit)) & bit) != 0u);
}

fn art_alpha(uv: vec2<f32>, bit: u32) -> f32 {
    let p = uv * vec2<f32>(textureDimensions(logical)) - 0.5;
    let at = vec2<i32>(floor(p));
    let frac = fract(p);
    let top = mix(mask(at, bit), mask(at + vec2<i32>(1, 0), bit), frac.x);
    let bottom = mix(mask(at + vec2<i32>(0, 1), bit), mask(at + vec2<i32>(1, 1), bit), frac.x);
    return mix(top, bottom, frac.y);
}

@fragment
fn compose(in: VertexOut) -> @location(0) vec4<f32> {
    let screen = vec2<i32>(in.position.xy);
    let relative = screen - vec2<i32>(composition.origin);
    let wide_shell = textureDimensions(overlay).x > composition.size.x;
    let overlay_x = select(relative.x, screen.x, wide_shell);
    let ui = textureLoad(overlay, vec2<i32>(overlay_x, relative.y), 0);
    let outside = relative.x < 0 || relative.x >= i32(composition.size.x);
    var colour = ui.rgb;
    if !outside && ui.a < 1.0 {
        let pixel = vec2<u32>(relative);
        let uv = (vec2<f32>(pixel) + 0.5) / vec2<f32>(composition.size);
        let world_rows = composition.world.x;
        let logical_at = vec2<i32>(vec2<u32>(
            pixel.x * textureDimensions(logical).x / composition.size.x,
            pixel.y * composition.world.y / max(world_rows, 1u),
        ));
        let show_scene = pixel.y < world_rows && (flags(logical_at) & 1u) != 0u;
        let preview = (composition.layers & 1u) != 0u;
        var behind: vec3<f32>;
        if show_scene && !preview {
            behind = textureLoad(scene, vec2<i32>(pixel), 0).rgb;
        } else if pixel.y >= world_rows && (composition.layers & 2u) != 0u {
            behind = textureLoad(banner, vec2<i32>(vec2<u32>(pixel.x, pixel.y - world_rows)), 0).rgb;
        } else {
            behind = textureSampleLevel(scaled, linear, uv, 0.0).rgb;
            if pixel.y >= composition.cabin.x && pixel.y < composition.cabin.y {
                let art = textureLoad(cabin, vec2<i32>(vec2<u32>(pixel.x, pixel.y - composition.cabin.x)), 0).rgb;
                behind = mix(behind, art, art_alpha(uv, 2u));
            }
            if pixel.y >= composition.console.x && pixel.y < composition.console.y {
                let art = textureLoad(console, vec2<i32>(vec2<u32>(pixel.x, pixel.y - composition.console.x)), 0).rgb;
                behind = mix(behind, art, art_alpha(uv, 4u));
            }
            if show_scene {
                let ship = textureLoad(scene, vec2<i32>(pixel), 0);
                behind = mix(behind, ship.rgb, ship.a);
            }
        }
        colour += behind * (1.0 - ui.a);
    }
    if composition.srgb != 0u {
        // The scene and UI already use display-space RGB. Cancel the surface's encoding.
        colour = select(colour / 12.92, pow((colour + 0.055) / 1.055, vec3<f32>(2.4)), colour > vec3<f32>(0.04045));
    }
    return vec4<f32>(colour, 1.0);
}
