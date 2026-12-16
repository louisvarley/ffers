//! The space behind everything.
//!
//! The galaxy's own light (the band, the central bulge, the dust lanes, the red clouds of
//! hydrogen and two small companion galaxies) is worked out once for a seed and kept in a
//! floating-point cube map. The stars are drawn for each pixel over it, so they stay sharp
//! at any resolution; their colours run with temperature, a few are many times brighter
//! than white (the bloom makes them glow) and they thin out behind the dust.
//!
//! Colours are in the picture's own gamma space, as everything else the renderer draws.

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

/// The colour of empty space: black, all but one step of the screen's.
pub const DEEP_SPACE: [f32; 3] = [0.0032, 0.0033, 0.0037];

/// One side of the cube map, in texels. The galaxy's light is soft, so a texel need not be
/// as small as a pixel: 1024 gives eleven to a degree.
const CUBE_SIDE: u32 = 1024;
const CUBE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

const BAKE_SHADER: &str = r#"
struct Face {
    // The face's centre and its right and down directions; w of the first is the seed.
    centre: vec4<f32>,
    right: vec4<f32>,
    down: vec4<f32>,
}
@group(0) @binding(0) var<uniform> face: Face;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) at: vec2<f32>,
}

@vertex
fn vs_face(@builtin(vertex_index) index: u32) -> Out {
    let x = f32((index << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(index & 2u) * 2.0 - 1.0;
    var out: Out;
    out.position = vec4<f32>(x, -y, 0.0, 1.0);
    out.at = vec2<f32>(x, y);
    return out;
}

fn pcg(x: u32) -> u32 {
    let v = x * 747796405u + 2891336453u;
    let w = ((v >> ((v >> 28u) + 4u)) ^ v) * 277803737u;
    return (w >> 22u) ^ w;
}
fn hash(p: vec3<f32>) -> f32 {
    let i = vec3<i32>(p);
    let h = pcg(bitcast<u32>(i.x) ^ pcg(bitcast<u32>(i.y) ^ pcg(bitcast<u32>(i.z))));
    return f32(h) / 4294967295.0;
}
fn noise(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let w = f * f * (3.0 - 2.0 * f);
    let a = mix(hash(i), hash(i + vec3<f32>(1.0, 0.0, 0.0)), w.x);
    let b = mix(hash(i + vec3<f32>(0.0, 1.0, 0.0)), hash(i + vec3<f32>(1.0, 1.0, 0.0)), w.x);
    let c = mix(hash(i + vec3<f32>(0.0, 0.0, 1.0)), hash(i + vec3<f32>(1.0, 0.0, 1.0)), w.x);
    let d = mix(hash(i + vec3<f32>(0.0, 1.0, 1.0)), hash(i + vec3<f32>(1.0, 1.0, 1.0)), w.x);
    return mix(mix(a, b, w.y), mix(c, d, w.y), w.z);
}
// Octaves of noise, 0..1 and about 0.5 on average. Each is shifted so their grids differ.
fn fbm(p: vec3<f32>, octaves: i32) -> f32 {
    var sum = 0.0;
    var total = 0.0;
    var weight = 0.5;
    var q = p;
    for (var k = 0; k < octaves; k += 1) {
        sum += noise(q) * weight;
        total += weight;
        q = q * 2.03 + vec3<f32>(17.1, 9.2, 5.7);
        weight *= 0.56;
    }
    return sum / total;
}
fn warp(p: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        fbm(p, 4),
        fbm(p + vec3<f32>(31.4, 1.7, 8.3), 4),
        fbm(p + vec3<f32>(5.9, 47.2, 21.8), 4),
    ) - vec3<f32>(0.5);
}

// A soft, ragged patch of light round a direction: a companion galaxy.
fn companion(d: vec3<f32>, centre: vec3<f32>, along: vec3<f32>, long: f32, short: f32, ragged: f32) -> f32 {
    let c = normalize(centre);
    if (dot(d, c) < 0.9) { return 0.0; }
    let a = normalize(along - c * dot(along, c));
    let b = cross(c, a);
    let at = vec2<f32>(dot(d, a) / long, dot(d, b) / short);
    return exp(-dot(at, at) * (0.5 + ragged * 1.5));
}

@fragment
fn fs_face(i: Out) -> @location(0) vec4<f32> {
    let d = normalize(face.centre.xyz + face.right.xyz * i.at.x + face.down.xyz * i.at.y);
    let shift = vec3<f32>(face.centre.w * 1.37, face.centre.w * 0.71, face.centre.w * 2.11);

    // The galaxy's centre lies in the plane y = 0.
    let core = normalize(vec3<f32>(0.46, 0.0, 0.89));
    let side = vec3<f32>(core.z, 0.0, -core.x);
    // The band is ragged: it is looked up a little away from where it is seen.
    let bent = d + warp(d * 3.1 + shift) * 0.11 + warp(d * 9.0 + shift) * 0.035;
    let latitude = bent.y / length(bent);
    let longitude = atan2(dot(bent, side), dot(bent, core));
    let inward = 0.5 + 0.5 * cos(longitude);

    // The disc: thicker and brighter toward the centre, and never gone altogether.
    let height = 0.075 + 0.075 * inward * inward;
    let across = latitude / height;
    let disc = (exp(-across * across) + 0.22 * exp(-abs(latitude) / 0.19))
        * (0.34 + 0.66 * pow(inward, 2.2));
    let b = vec2<f32>(longitude / 0.34, latitude / 0.17);
    let bulge = exp(-dot(b, b));

    // Star clouds: large bright knots, then grain.
    let knots = smoothstep(0.30, 0.74, fbm(bent * 7.0 + shift, 6));
    let grain = smoothstep(0.25, 0.75, fbm(bent * 31.0 + shift, 5));
    let clouds = (0.35 + 1.35 * knots) * (0.68 + 0.64 * grain);

    // Dust: drawn out along the plane, thickest along its middle, where it splits the
    // band in two near the centre.
    let flat = vec3<f32>(bent.x, bent.y * 2.8, bent.z);
    let curl = warp(flat * 5.0 + shift) * 0.55;
    let sheet = fbm(flat * 6.5 + curl + shift, 7);
    let threads = 1.0 - abs(2.0 * fbm(flat * 13.0 + curl * 2.2 + shift * 1.7, 6) - 1.0);
    let lane = latitude + 0.006 - 0.05 * (fbm(d * 4.0 + shift, 4) - 0.5);
    let middle = exp(-(lane / 0.034) * (lane / 0.034));
    let around = exp(-(latitude / 0.115) * (latitude / 0.115));
    let toward = 0.35 + 0.65 * smoothstep(-0.2, 0.9, cos(longitude));
    let depth = toward * (middle * smoothstep(0.37, 0.62, sheet) * 2.6
        + around * smoothstep(0.50, 0.70, sheet) * 1.5
        + around * smoothstep(0.80, 0.97, threads) * smoothstep(0.38, 0.62, sheet) * 1.1);
    // Dust takes more blue than red, so what shines through is browner.
    let through = exp(-depth * vec3<f32>(0.80, 1.00, 1.27));

    let disc_tint = mix(vec3<f32>(0.90, 0.91, 0.95), vec3<f32>(1.0, 0.91, 0.78), inward * inward);
    var light = disc_tint * disc * clouds * 0.112
        + vec3<f32>(1.0, 0.85, 0.63) * bulge * (0.55 + 0.45 * clouds) * 0.17;
    light *= through;

    // Clouds of glowing hydrogen where stars are being born, near the middle of the plane.
    let born = fbm(bent * 17.0 + shift * 3.1, 5);
    let wisps = fbm(bent * 55.0 + shift, 4);
    let near = exp(-(latitude / 0.045) * (latitude / 0.045));
    let hydrogen = smoothstep(0.66, 0.82, born) * near * smoothstep(0.30, 0.70, wisps);
    light += vec3<f32>(0.120, 0.030, 0.043) * hydrogen * mix(vec3<f32>(1.0), through, 0.5);

    // The faint glow of everything else, a little uneven.
    light += vec3<f32>(0.0045, 0.0045, 0.0048) * smoothstep(0.35, 0.75, fbm(d * 2.3 + shift, 5))
        * exp(-abs(d.y) / 0.5);

    let ragged = fbm(d * 42.0 + shift, 5);
    let large = companion(d, vec3<f32>(-0.31, -0.42, 0.85), vec3<f32>(1.0, 0.4, 0.0), 0.075, 0.052, ragged);
    let small = companion(d, vec3<f32>(-0.55, -0.55, 0.63), vec3<f32>(0.2, 1.0, 0.3), 0.036, 0.024, ragged);
    let far = companion(d, vec3<f32>(0.20, 0.55, -0.81), vec3<f32>(1.0, -0.5, 0.1), 0.030, 0.009, 0.5);
    light += vec3<f32>(0.100, 0.100, 0.106) * (large + small * 0.8) * (0.25 + 1.5 * ragged * ragged)
        + vec3<f32>(0.085, 0.078, 0.070) * far;

    // How crowded the stars are here: more along the galaxy, fewer where dust hides them.
    let crowd = (0.16 + 0.80 * disc + 0.90 * bulge + 0.8 * (large + small))
        * (0.55 + 0.75 * knots) * mix(1.0, through.g, 0.85);
    return vec4<f32>(light, clamp(crowd, 0.0, 1.6));
}
"#;

const DRAW_SHADER: &str = r#"
struct View {
    // View space to the sky's: each is one of the sky's axes in view space.
    x: vec4<f32>,
    y: vec4<f32>,
    z: vec4<f32>,
    // The projection's x and y scales, the width in pixels drawn and the y offset.
    scale: vec4<f32>,
    // Seed, strength, and the stars' radial zoom and trail length.
    params: vec4<f32>,
    // Empty space's colour, and whether the stars are on.
    space: vec4<f32>,
    // Directions that bend light, and the angle of each one's ring (0: none).
    lenses: array<vec4<f32>, 4>,
}
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var galaxy: texture_cube<f32>;
@group(0) @binding(2) var smooth_sampler: sampler;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_sky(@builtin(vertex_index) index: u32) -> Out {
    let x = f32((index << 1u) & 2u);
    let y = f32(index & 2u);
    var out: Out;
    out.position = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(x, y);
    return out;
}

fn pcg3(v: vec3<u32>) -> vec3<u32> {
    var s = v * 1664525u + 1013904223u;
    s.x += s.y * s.z;
    s.y += s.z * s.x;
    s.z += s.x * s.y;
    s ^= s >> vec3<u32>(16u);
    s.x += s.y * s.z;
    s.y += s.z * s.x;
    s.z += s.x * s.y;
    return s;
}
fn hash33(cell: vec3<i32>, salt: u32) -> vec3<f32> {
    let h = pcg3(bitcast<vec3<u32>>(cell) + vec3<u32>(salt, salt * 7u, salt * 13u));
    return vec3<f32>(h >> vec3<u32>(8u)) / 16777215.0;
}

// A star's colour for how hot it is, with the share of each kind among those one sees.
fn temperature(t: f32) -> vec3<f32> {
    if (t < 0.07) { return vec3<f32>(0.70, 0.79, 1.0); }
    if (t < 0.24) { return vec3<f32>(0.86, 0.90, 1.0); }
    if (t < 0.45) { return vec3<f32>(1.0, 0.98, 0.95); }
    if (t < 0.66) { return vec3<f32>(1.0, 0.93, 0.82); }
    if (t < 0.89) { return vec3<f32>(1.0, 0.83, 0.62); }
    return vec3<f32>(1.0, 0.70, 0.47);
}

// One layer of stars: at most one in each cell of a grid `cells` to the sphere's radius,
// there with `chance`. `faintest` is the dimmest of them and few are many times that.
// `size` is in pixels, `pixel` one pixel's angle. `span` draws it out into a trail.
fn layer(d: vec3<f32>, span: vec3<f32>, cells: f32, chance: f32, faintest: f32, size: f32, pixel: f32, salt: u32) -> vec3<f32> {
    let p = d * cells;
    let cell = vec3<i32>(floor(p));
    let h = hash33(cell, salt);
    if (h.x > chance) {
        return vec3<f32>(0.0);
    }
    let centre = vec3<f32>(cell) + vec3<f32>(0.5) + (hash33(cell, salt + 1u) - vec3<f32>(0.5)) * 0.6;
    let along = p - centre;
    var across = along - d * dot(along, d);
    let segment = span * cells;
    across -= segment * clamp(dot(across, segment) / max(dot(segment, segment), 1.0e-12), -1.0, 1.0);
    // A star may not outgrow its cell: where a cell is only a few pixels it dims instead.
    let want = pixel * cells * size;
    let used = min(want, 0.3);
    let r = length(across) / max(used, 1.0e-6);
    let brightness = faintest * pow(1.0 - 0.985 * h.y, -0.8) * (used / max(want, 1.0e-6));
    // Faint stars show little colour to the eye.
    let colour = mix(vec3<f32>(0.93), temperature(h.z), clamp(0.35 + brightness * 1.6, 0.0, 1.0));
    return colour * (brightness * exp(-r * r * 2.0));
}

fn stars(d: vec3<f32>, span: vec3<f32>, pixel: f32) -> vec3<f32> {
    let crowd = textureSampleLevel(galaxy, smooth_sampler, d, 0.0).a;
    let salt = u32(abs(view.params.x) * 977.0);
    return layer(d, span, 520.0, 0.20 * crowd, 0.035, 1.15, pixel, salt + 11u)
         + layer(d, span, 230.0, 0.07 + 0.20 * crowd, 0.070, 1.25, pixel, salt + 23u)
         + layer(d, span, 90.0, 0.07 + 0.08 * crowd, 0.15, 1.45, pixel, salt + 37u)
         + layer(d, span, 28.0, 0.07 + 0.02 * crowd, 0.36, 1.75, pixel, salt + 53u);
}

// Light passing a lens is drawn toward it, so what is seen near its ring comes from near
// the middle behind it or from the far side: stars stretch into arcs round the ring.
fn bend(seen: vec3<f32>) -> vec3<f32> {
    var v = seen;
    for (var k = 0; k < 4; k += 1) {
        let lens = view.lenses[k];
        if (lens.w <= 0.0) {
            continue;
        }
        let along = dot(v, lens.xyz);
        let angle = acos(clamp(along, -1.0, 1.0));
        let reach = lens.w * 3.4;
        let aside = v - lens.xyz * along;
        let far = length(aside);
        if (angle >= reach || far < 1.0e-5) {
            continue;
        }
        // The pull of a point mass, eased away so that the sky far off is not moved.
        let pull = lens.w * lens.w / max(angle, lens.w * 0.3)
            * (1.0 - smoothstep(lens.w * 1.3, reach, angle));
        let turned = angle - pull;
        v = lens.xyz * cos(turned) + aside / far * sin(turned);
    }
    return v;
}

fn ray(p: vec2<f32>) -> vec3<f32> {
    let v = bend(normalize(vec3<f32>(p, 1.0)));
    return normalize(vec3<f32>(dot(view.x.xyz, v), dot(view.y.xyz, v), dot(view.z.xyz, v)));
}

@fragment
fn fs_sky(i: Out) -> @location(0) vec4<f32> {
    if (view.params.y <= 0.0) { return vec4<f32>(0.0, 0.0, 0.0, 1.0); }
    let ndc = vec2<f32>(i.uv.x * 2.0 - 1.0, 1.0 - i.uv.y * 2.0);
    let p = vec2<f32>(ndc.x / view.scale.x, (ndc.y - view.scale.w) / view.scale.y);
    let d = ray(p);
    // One pixel's angle, for the stars' sharp points.
    let pixel = 2.0 / (view.scale.x * view.scale.z);
    var colour = view.space.rgb + textureSampleLevel(galaxy, smooth_sampler, d, 0.0).rgb;
    if (view.space.w > 0.5) {
        let zoom = view.params.z;
        let smear = view.params.w;
        if (smear > 0.0) {
            // Trace back from this pixel to the head, then outward to find heads whose
            // inward trails reach here. Stretch the same stars in place.
            let head = p / zoom;
            let end = head / (1.0 - smear);
            var field = stars(ray(head), vec3<f32>(0.0), pixel);
            let steps = clamp(ceil(length(end - head) * 760.0), 1.0, 20.0);
            for (var k = 0.0; k < steps; k += 1.0) {
                let t = (k + 0.5) / steps;
                let at = ray(mix(head, end, t));
                let span = ray(mix(head, end, t + 0.5 / steps)) - at;
                let fade = 1.0 - t;
                field = max(field, stars(at, span, pixel) * fade * fade);
            }
            colour += field;
        } else {
            colour += stars(d, vec3<f32>(0.0), pixel);
        }
    }
    // The faint glow spans few of the screen's steps: scatter the rounding so it does not
    // show as rings.
    let scatter = fract(52.9829189 * fract(dot(i.position.xy, vec2<f32>(0.06711056, 0.00583715))));
    colour = max(colour + vec3<f32>((scatter - 0.5) / 255.0), vec3<f32>(0.0));
    return vec4<f32>(colour * view.params.y, 1.0);
}
"#;

/// What one picture's sky is seen with.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct View {
    pub rows: [[f32; 4]; 3],
    /// The projection's x and y scales, the width drawn in pixels and the y offset.
    pub scale: [f32; 4],
    /// Seed, strength, star zoom and trail.
    pub params: [f32; 4],
    /// Empty space's colour, and stars on (w).
    pub space: [f32; 4],
    /// See [`crate::Sky::lenses`].
    pub lenses: [[f32; 4]; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Face {
    centre: [f32; 4],
    right: [f32; 4],
    down: [f32; 4],
}

/// The cube map's six faces in the GPU's order: centre, then the directions of its columns
/// and rows.
const FACES: [[[f32; 3]; 3]; 6] = [
    [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, -1.0, 0.0]],
    [[-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]],
    [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
    [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]],
    [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0]],
    [[0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]],
];

pub(crate) struct Space {
    bake: wgpu::RenderPipeline,
    draw: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    /// The galaxy's cube map and the seed (its bits) it was made for.
    galaxy: Option<(u32, wgpu::TextureView)>,
    /// This picture's view, refilled each frame instead of reallocated.
    view: crate::FrameBuffer,
    /// The bind group for `view` and the galaxy, kept until either changes.
    view_group: Option<wgpu::BindGroup>,
}

impl Space {
    /// `target`, `depth` and `multisample` are those of the pass the sky is drawn in.
    pub(crate) fn new(
        device: &wgpu::Device,
        target: &[Option<wgpu::ColorTargetState>],
        depth: wgpu::DepthStencilState,
        multisample: wgpu::MultisampleState,
    ) -> Self {
        let pipeline = |label: &str,
                        source: &str,
                        vertex: &str,
                        fragment: &str,
                        depth: Option<wgpu::DepthStencilState>,
                        multisample: wgpu::MultisampleState,
                        target: &[Option<wgpu::ColorTargetState>]| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vertex),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: depth,
                multisample,
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: target,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            bake: pipeline(
                "galaxy bake",
                BAKE_SHADER,
                "vs_face",
                "fs_face",
                None,
                Default::default(),
                &[Some(CUBE_FORMAT.into())],
            ),
            draw: pipeline(
                "sky",
                DRAW_SHADER,
                "vs_sky",
                "fs_sky",
                Some(depth),
                multisample,
                target,
            ),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("sky sampler"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            galaxy: None,
            view: crate::FrameBuffer::new("sky view", wgpu::BufferUsages::UNIFORM),
            view_group: None,
        }
    }

    /// Make the seed's galaxy if it is not the one held.
    fn bake(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, seed: f32) {
        if self
            .galaxy
            .as_ref()
            .is_some_and(|(held, _)| *held == seed.to_bits())
        {
            return;
        }
        let cube = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("galaxy"),
            size: wgpu::Extent3d {
                width: CUBE_SIDE,
                height: CUBE_SIDE,
                depth_or_array_layers: 6,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: CUBE_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        for (layer, [centre, right, down]) in FACES.iter().enumerate() {
            let wide = |v: &[f32; 3], w: f32| [v[0], v[1], v[2], w];
            let face = Face {
                centre: wide(centre, seed),
                right: wide(right, 0.0),
                down: wide(down, 0.0),
            };
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("galaxy face"),
                contents: bytemuck::bytes_of(&face),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("galaxy face"),
                layout: &self.bake.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            });
            let view = cube.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: layer as u32,
                array_layer_count: Some(1),
                ..Default::default()
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("galaxy face"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.bake);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([encoder.finish()]);
        let view = cube.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        });
        self.galaxy = Some((seed.to_bits(), view));
        // The bind group names the old cube map.
        self.view_group = None;
    }

    /// What [`Self::draw`] needs for one picture.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: View,
    ) -> wgpu::BindGroup {
        self.bake(device, queue, view.params[0]);
        let buffer = self
            .view
            .upload(device, queue, bytemuck::bytes_of(&view))
            .expect("a sky view is never empty");
        let galaxy = &self.galaxy.as_ref().expect("baked above").1;
        let layout = self.draw.get_bind_group_layout(0);
        let sampler = &self.sampler;
        let group = self.view_group.get_or_insert_with(|| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sky"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(galaxy),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                ],
            })
        });
        group.clone()
    }

    /// Fill the pass with the sky. Leaves its own bind group at 0.
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, group: &wgpu::BindGroup) {
        pass.set_pipeline(&self.draw);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
    }
}
