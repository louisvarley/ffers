//! Volumes: soft shapes the shader builds from noise instead of from faces. Fire and smoke are
//! marched through a sphere, a hyperspace rift is a tunnel seen through its mouth, and
//! lightning, glows and dust are cheap flat ones. All are blended premultiplied, so one can
//! both add light and hide what lies behind it.

use bytemuck::{Pod, Zeroable};

/// What a [`Volume`] is, and what its `params` then mean.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VolumeKind {
    /// A ball of burning gas and smoke. `params`: age in seconds, seed, heat (0 is cold smoke,
    /// 1 white-hot), opacity. `colour` is the smoke's, `axis` points to the sun.
    #[default]
    Fire,
    /// A tunnel punched into space. `params`: seconds, seed, brightness, flow (1 draws matter
    /// in, -1 throws it out). `axis` is the way the tunnel runs, `colour` its tint.
    Rift,
    /// A stroke of lightning or a spark from `centre` to `axis`, `radius` wide.
    /// `params.z` is its brightness.
    Bolt,
    /// A round light. `params.z` is its brightness; with `params.w` above zero it is a thin
    /// shell of that share of the radius (a shock front) instead.
    Glow,
    /// A soft clump of smoke or dust. `params`: age, seed, unused, opacity.
    Puff,
    /// A glow or shock front at a rift's mouth, using the mouth's depth.
    RiftGlow,
}

/// One volume at `centre` (view space), `radius` across the sphere it fills.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Volume {
    pub kind: VolumeKind,
    pub centre: [f32; 3],
    pub radius: f32,
    /// The sun's way (or, for a bolt, its far end).
    pub axis: [f32; 3],
    /// A direction fixed in the world, so a pattern rolls with the world and not the screen.
    pub up: [f32; 3],
    pub colour: [f32; 3],
    pub params: [f32; 4],
    /// How much of the fine ray march to use: 0 is the standard count, 1 the finest.
    pub quality: f32,
    /// Six-way lighting for smoke, a level for each way a surface can face:
    /// +x, -x, +y and -y.
    pub lights: [f32; 4],
    /// +z, -z, the ambient level and a spare.
    pub lights2: [f32; 4],
    /// The colour the lit smoke takes where the light falls.
    pub light_colour: [f32; 3],
}

impl Volume {
    /// Light this volume's smoke from the sun (`axis`), the sky above and the
    /// ground below, all in view space. A six-way map lets a puff show its sunlit
    /// side, its dark side and the sky and ground round it.
    pub fn lit_by(&mut self, sun_colour: [f32; 3], sky: [f32; 3], ground: [f32; 3]) {
        let (lights, lights2, colour) = six_way(self.axis, sun_colour, sky, ground);
        self.lights = lights;
        self.lights2 = lights2;
        self.light_colour = colour;
    }
}

/// Six-way light levels for smoke facing along the view's axes, from the sun's
/// way, its colour, the sky above and the ground below: (+x, -x, +y, -y),
/// (+z, -z, ambient) and the light's colour.
pub fn six_way(
    sun: [f32; 3],
    sun_colour: [f32; 3],
    sky: [f32; 3],
    ground: [f32; 3],
) -> ([f32; 4], [f32; 4], [f32; 3]) {
    let luminance = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let length = (sun[0] * sun[0] + sun[1] * sun[1] + sun[2] * sun[2]).sqrt();
    let sun = if length > 1.0e-6 {
        sun.map(|c| c / length)
    } else {
        [0.0, 1.0, 0.0]
    };
    let strength = luminance(sun_colour).max(0.2);
    let ways = [
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
    ];
    let mut level = [0.0; 6];
    for (i, way) in ways.iter().enumerate() {
        // The sky above, the ground below, half and half to the sides.
        let ambient =
            luminance(ground) + (luminance(sky) - luminance(ground)) * (0.5 + 0.5 * way[1]);
        let facing = (0..3).map(|k| way[k] * sun[k]).sum::<f32>().max(0.0);
        level[i] = ambient + facing * strength;
    }
    (
        [level[0], level[1], level[2], level[3]],
        [level[4], level[5], 0.05, 0.0],
        sun_colour,
    )
}

/// The fire flipbook's frames, and how many texels square each one is.
pub(crate) const FLIPBOOK_FRAMES: u32 = 8;
pub(crate) const FLIPBOOK_SIZE: u32 = 64;

/// The fire flipbook: frames of a rising, churning plume, each `FLIPBOOK_SIZE`
/// square, red for density and green for heat. Generated once, so the shader can
/// animate a sequence of fire and smoke shapes without an art file.
pub(crate) fn flipbook() -> Vec<u8> {
    let size = FLIPBOOK_SIZE as usize;
    let mut data = Vec::with_capacity(size * size * 4 * FLIPBOOK_FRAMES as usize);
    for frame in 0..FLIPBOOK_FRAMES {
        let f = frame as f32;
        for y in 0..size {
            for x in 0..size {
                let u = (x as f32 + 0.5) / size as f32;
                let v = (y as f32 + 0.5) / size as f32;
                // From the foot (v = 1) up the plume (v = 0): it widens and curls.
                let up = 1.0 - v;
                let middle = 0.5 + 0.1 * (up * 5.5 + f * 0.45).sin();
                let width = 0.08 + 0.3 * up + 0.04 * (up * 8.0 + f).sin();
                let across = (u - middle).abs() / width;
                let churn = fbm(u * 5.0 + f * 0.21, up * 7.0 - f * 0.5);
                let body = (1.0 - across).max(0.0);
                let density = smoothstep(0.0, 0.3, body)
                    * smoothstep(0.22, 0.8, churn * 0.75 + body * 0.35)
                    * (1.0 - 0.55 * up);
                let heat = (density * (1.0 - up * 0.8)).clamp(0.0, 1.0);
                data.extend([
                    (density * 255.0) as u8,
                    (heat * 255.0) as u8,
                    0,
                    (density * 255.0) as u8,
                ]);
            }
        }
    }
    data
}

fn smoothstep(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn hash(ix: i32, iy: i32) -> f32 {
    let mut h = (ix as u32).wrapping_mul(374_761_393) ^ (iy as u32).wrapping_mul(668_265_263);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) & 0xffff) as f32 / 65535.0
}

fn noise(x: f32, y: f32) -> f32 {
    let (ix, iy) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - ix as f32, y - iy as f32);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let a = hash(ix, iy);
    let b = hash(ix + 1, iy);
    let c = hash(ix, iy + 1);
    let d = hash(ix + 1, iy + 1);
    let top = a + (b - a) * sx;
    let bottom = c + (d - c) * sx;
    top + (bottom - top) * sy
}

fn fbm(x: f32, y: f32) -> f32 {
    noise(x, y) * 0.55
        + noise(x * 2.03 + 7.1, y * 2.07 + 3.3) * 0.3
        + noise(x * 4.11 + 1.7, y * 4.19 + 9.2) * 0.15
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct VolumeVertex {
    centre: [f32; 3],
    radius: f32,
    axis: [f32; 3],
    kind: f32,
    up: [f32; 3],
    /// The batch's shared depth units (1 for a batch with a depth of its own).
    depth_scale: f32,
    colour: [f32; 3],
    quality: f32,
    params: [f32; 4],
    lights: [f32; 4],
    lights2: [f32; 4],
    light_colour: [f32; 3],
}

impl VolumeVertex {
    /// The volume as the GPU reads it, or `None` when none of it can show.
    pub(crate) fn new(volume: &Volume, near: f32, depth_scale: f32) -> Option<Self> {
        let reach = match volume.kind {
            VolumeKind::Bolt => {
                if volume.centre[2] < near || volume.axis[2] < near {
                    return None;
                }
                f32::MAX
            }
            VolumeKind::Rift => volume.radius * 2.4,
            _ => volume.radius * 1.2,
        };
        let behind = volume.centre[2] < -reach.min(1.0e30);
        (!behind && volume.radius > 0.0).then_some(Self {
            centre: volume.centre,
            radius: volume.radius,
            axis: volume.axis,
            kind: volume.kind as u32 as f32,
            up: volume.up,
            depth_scale,
            colour: volume.colour,
            quality: volume.quality,
            params: volume.params,
            lights: volume.lights,
            lights2: volume.lights2,
            light_colour: volume.light_colour,
        })
    }
}

pub(crate) fn pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    depth: wgpu::DepthStencilState,
    multisample: wgpu::MultisampleState,
) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("volume shader"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let buffers = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<VolumeVertex>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32, 2 => Float32x3, 3 => Float32,
            4 => Float32x3, 5 => Float32, 6 => Float32x3, 7 => Float32,
            8 => Float32x4, 9 => Float32x4, 10 => Float32x4, 11 => Float32x3
        ],
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("volumes"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_volume"),
            compilation_options: Default::default(),
            buffers: &[Some(buffers)],
        },
        primitive: Default::default(),
        depth_stencil: Some(depth),
        multisample,
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_volume"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

const SHADER: &str = r#"
struct Uniforms {
    scale: vec4<f32>,
    viewport: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(1) @binding(0) var fire_frames: texture_2d_array<f32>;
@group(1) @binding(1) var fire_sampler: sampler;

struct Out {
    @builtin(position) position: vec4<f32>,
    // The eye's ray to this pixel (view space); for a bolt, the pixel's place.
    @location(0) ray: vec3<f32>,
    @location(1) @interpolate(flat) centre: vec3<f32>,
    @location(2) @interpolate(flat) radius: f32,
    @location(3) @interpolate(flat) axis: vec3<f32>,
    @location(4) @interpolate(flat) kind: f32,
    @location(5) @interpolate(flat) up: vec3<f32>,
    @location(6) @interpolate(flat) colour: vec3<f32>,
    @location(7) @interpolate(flat) params: vec4<f32>,
    // A bolt's ends and width in pixels.
    @location(8) @interpolate(flat) ends: vec4<f32>,
    @location(9) @interpolate(flat) wide: f32,
    @location(10) @interpolate(flat) quality: f32,
    @location(11) @interpolate(flat) lights: vec4<f32>,
    @location(12) @interpolate(flat) lights2: vec4<f32>,
    @location(13) @interpolate(flat) light_colour: vec3<f32>,
};

fn corner(index: u32) -> vec2<f32> {
    var xs = array<f32, 6>(-1.0, 1.0, 1.0, -1.0, 1.0, -1.0);
    var ys = array<f32, 6>(-1.0, -1.0, 1.0, -1.0, 1.0, 1.0);
    return vec2<f32>(xs[index], ys[index]);
}

fn project(p: vec3<f32>) -> vec2<f32> {
    return vec2<f32>(p.x * u.scale.x / p.z, p.y * u.scale.y / p.z + u.scale.w);
}

@vertex
fn vs_volume(
    @builtin(vertex_index) index: u32,
    @location(0) centre: vec3<f32>,
    @location(1) radius: f32,
    @location(2) axis: vec3<f32>,
    @location(3) kind: f32,
    @location(4) up: vec3<f32>,
    @location(5) depth_scale: f32,
    @location(6) colour: vec3<f32>,
    @location(7) quality: f32,
    @location(8) params: vec4<f32>,
    @location(9) lights: vec4<f32>,
    @location(10) lights2: vec4<f32>,
    @location(11) light_colour: vec3<f32>,
) -> Out {
    var out: Out;
    out.centre = centre;
    out.radius = radius;
    out.axis = axis;
    out.kind = kind;
    out.up = up;
    out.colour = colour;
    out.params = params;
    out.ends = vec4<f32>(0.0);
    out.wide = 0.0;
    out.quality = quality;
    out.lights = lights;
    out.lights2 = lights2;
    out.light_colour = light_colour;
    let at = corner(index);
    let half_view = u.viewport.xy * 0.5;
    if (kind > 1.5 && kind < 2.5) {
        let sa = project(centre) * half_view;
        let sb = project(axis) * half_view;
        // The stroke tapers with distance: its width at each end, kept in step across
        // the screen by the fragment shader. A stroke close to the eye is capped.
        let cap = half_view.y * 0.03;
        let wide_a = clamp(radius * 0.5 * u.scale.x / centre.z * half_view.x, 0.6, cap);
        let wide_b = clamp(radius * 0.5 * u.scale.x / axis.z * half_view.x, 0.6, cap);
        let wide = max(wide_a, wide_b);
        var along = sb - sa;
        let length_px = length(along);
        along = select(vec2<f32>(1.0, 0.0), along / max(length_px, 1.0e-3), length_px > 1.0e-3);
        let across = vec2<f32>(-along.y, along.x);
        let reach = wide * 6.0 + 2.0;
        let t = at.x * 0.5 + 0.5;
        let point = mix(sa - along * reach, sb + along * reach, t) + across * at.y * reach;
        let w = mix(centre.z, axis.z, t);
        // Every corner has the same w, so the pixel's place is interpolated straight across a
        // stroke however long it is; the depth is one over the depth, as the screen sees it.
        out.position = vec4<f32>(point / half_view, u.scale.z * 1.02 / depth_scale / w, 1.0);
        out.ray = vec3<f32>(point, 0.0);
        out.ends = vec4<f32>(sa, sb);
        out.wide = wide;
        return out;
    }
    var extent = 1.15;
    if (kind > 0.5 && kind < 1.5) {
        extent = 2.3;
    }
    let reach = radius * extent;
    let distance = length(centre);
    // Where the shape stands among solid things: a cloud of gas is hidden only by what is
    // well in front of its middle, a tunnel's mouth by whatever crosses its plane.
    var front = centre.z;
    if (kind < 0.5 || kind > 2.5) {
        front = max(centre.z - radius * 0.5, centre.z * 0.5);
    }
    let level = u.scale.z * 1.02 / depth_scale;
    let mouth_depth = u.scale.z / depth_scale * centre / max(dot(centre, centre), 1.0e-4);
    let at_mouth = (kind > 0.5 && kind < 1.5) || kind > 4.5;
    if (distance < reach * 1.4 || centre.z < reach) {
        // Close to or inside it: the whole view.
        let ndc = at;
        let depth = clamp(level / max(front, u.scale.z), 0.0, 1.0);
        out.ray = vec3<f32>(ndc.x / u.scale.x, (ndc.y - u.scale.w) / u.scale.y, 1.0);
        out.position = vec4<f32>(ndc, select(depth, dot(mouth_depth, out.ray), at_mouth), 1.0);
        return out;
    }
    let forward = centre / distance;
    var side = cross(vec3<f32>(0.0, 1.0, 0.0), forward);
    side = side / max(length(side), 1.0e-4);
    let rise = cross(forward, side);
    let p = centre + (side * at.x + rise * at.y) * reach * 1.08;
    out.position = vec4<f32>(
        p.x * u.scale.x,
        p.y * u.scale.y + u.scale.w * p.z,
        select(level / max(front, u.scale.z) * p.z, dot(mouth_depth, p), at_mouth),
        p.z,
    );
    // The ray is linear across the flat quad.
    out.ray = p;
    return out;
}

fn pcg(x: u32) -> u32 {
    let v = x * 747796405u + 2891336453u;
    let w = ((v >> ((v >> 28u) + 4u)) ^ v) * 277803737u;
    return (w >> 22u) ^ w;
}
fn hash3(p: vec3<f32>) -> f32 {
    let i = vec3<u32>(vec3<i32>(p));
    return f32(pcg(i.x ^ pcg(i.y ^ pcg(i.z)))) / 4294967295.0;
}
fn noise3(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let w = f * f * (3.0 - 2.0 * f);
    let a = mix(hash3(i), hash3(i + vec3<f32>(1.0, 0.0, 0.0)), w.x);
    let b = mix(hash3(i + vec3<f32>(0.0, 1.0, 0.0)), hash3(i + vec3<f32>(1.0, 1.0, 0.0)), w.x);
    let c = mix(hash3(i + vec3<f32>(0.0, 0.0, 1.0)), hash3(i + vec3<f32>(1.0, 0.0, 1.0)), w.x);
    let d = mix(hash3(i + vec3<f32>(0.0, 1.0, 1.0)), hash3(i + vec3<f32>(1.0, 1.0, 1.0)), w.x);
    return mix(mix(a, b, w.y), mix(c, d, w.y), w.z);
}
fn fbm(p: vec3<f32>) -> f32 {
    return noise3(p) * 0.53 + noise3(p * 2.03 + 17.1) * 0.27 + noise3(p * 4.11 + 5.3) * 0.13
        + noise3(p * 8.17 + 31.7) * 0.07;
}
// Rounded lumps, as smoke billows.
fn billow(p: vec3<f32>) -> f32 {
    let a = abs(noise3(p) * 2.0 - 1.0);
    let b = abs(noise3(p * 2.07 + 11.3) * 2.0 - 1.0);
    let c = abs(noise3(p * 4.19 + 3.7) * 2.0 - 1.0);
    return a * 0.6 + b * 0.28 + c * 0.12;
}
// The curl of a noise field: a swirling motion that neither piles up nor
// thins out, so smoke rolls instead of smearing.
fn curl3(p: vec3<f32>) -> vec3<f32> {
    let e = 0.2;
    let n = noise3(p);
    let dx = (noise3(p + vec3<f32>(e, 0.0, 0.0)) - n) / e;
    let dy = (noise3(p + vec3<f32>(0.0, e, 0.0)) - n) / e;
    let dz = (noise3(p + vec3<f32>(0.0, 0.0, e)) - n) / e;
    return vec3<f32>(dy - dz, dz - dx, dx - dy);
}
// The fire flipbook: an animated sequence of plume shapes, crossfaded so the
// frames do not step. `age` is seconds; the frames run at twelve a second.
fn flipbook(uv: vec2<f32>, age: f32) -> f32 {
    let frame = max(age, 0.0) * 12.0;
    let first = i32(frame) % 8;
    let second = (first + 1) % 8;
    let a = textureSampleLevel(fire_frames, fire_sampler, uv, first, 0.0).r;
    let b = textureSampleLevel(fire_frames, fire_sampler, uv, second, 0.0).r;
    return mix(a, b, fract(frame));
}
// A surface's light from the six-way map: a level for each way it can face,
// plus the ambient. Zero lights fall back to facing the sun.
fn six_way(
    n: vec3<f32>,
    lights: vec4<f32>,
    lights2: vec4<f32>,
    sun: vec3<f32>,
    sun_colour: vec3<f32>,
) -> vec3<f32> {
    let px = max(n.x, 0.0) * lights.x;
    let nx = max(-n.x, 0.0) * lights.y;
    let py = max(n.y, 0.0) * lights.z;
    let ny = max(-n.y, 0.0) * lights.w;
    let pz = max(n.z, 0.0) * lights2.x;
    let nz = max(-n.z, 0.0) * lights2.y;
    let ambient = lights2.z;
    let direct = px + nx + py + ny + pz + nz;
    let warm = clamp(direct / max(direct + ambient, 1.0e-4), 0.0, 1.0);
    return mix(vec3<f32>(1.0), sun_colour, warm) * (direct + ambient);
}
// Six-way light, or the sun alone where no map was given.
fn lit_face(
    n: vec3<f32>,
    lights: vec4<f32>,
    lights2: vec4<f32>,
    sun: vec3<f32>,
    sun_colour: vec3<f32>,
) -> vec3<f32> {
    let any = lights.x + lights.y + lights.z + lights.w + lights2.x + lights2.y + lights2.z;
    if (any < 0.001) {
        return vec3<f32>(0.55 + 0.45 * max(dot(n, sun), 0.0));
    }
    return six_way(n, lights, lights2, sun, sun_colour);
}

// The light of a body at a temperature from 0 (barely glowing) to 1 (white-hot).
fn blackbody(t: f32) -> vec3<f32> {
    var c = mix(vec3<f32>(0.0), vec3<f32>(0.55, 0.035, 0.004), smoothstep(0.05, 0.3, t));
    c = mix(c, vec3<f32>(1.5, 0.3, 0.02), smoothstep(0.3, 0.52, t));
    c = mix(c, vec3<f32>(2.8, 1.25, 0.22), smoothstep(0.52, 0.75, t));
    return mix(c, vec3<f32>(4.2, 3.4, 2.2), smoothstep(0.75, 1.05, t));
}

// Nothing here writes depth and the colour is premultiplied, so a pixel that is
// not covered returns zero. (`discard` in these functions does not compile under
// DirectX 12.)
fn fire(i: Out) -> vec4<f32> {
    let rd = normalize(i.ray);
    let origin = -i.centre / i.radius;
    let b = dot(origin, rd);
    let disc = b * b - dot(origin, origin) + 1.0;
    if (disc <= 0.0) {
        return vec4<f32>(0.0);
    }
    let start = max(-b - sqrt(disc), 0.0);
    let finish = -b + sqrt(disc);
    if (finish <= start) {
        return vec4<f32>(0.0);
    }
    let age = i.params.x;
    let seed = vec3<f32>(fract(i.params.y * 0.1031) * 53.0, fract(i.params.y * 0.1137) * 47.0, 7.0);
    let heat = i.params.z;
    let opacity = i.params.w;
    let sun = i.axis;
    // Quality sets how finely the ray is cut: a few steps for a far puff, the
    // finest for a fire in the face.
    let steps = u32(clamp(9.0 + 25.0 * clamp(i.quality, 0.0, 1.0), 8.0, 34.0));
    let step = (finish - start) / f32(steps);
    // A different start in neighbouring pixels hides the steps.
    let jitter = fract(52.9829189 * fract(dot(i.position.xy, vec2<f32>(0.06711056, 0.00583715))));
    var light = vec3<f32>(0.0);
    var clear = 1.0;
    var k = 0u;
    loop {
        if (k >= steps) {
            break;
        }
        let p = origin + rd * (start + (f32(k) + jitter) * step);
        // As it cools the cloud is torn into finer and finer curls.
        let torn = 1.0 - clamp(heat, 0.0, 1.0);
        // The ball itself is pushed out of shape, more as it ages, so that no round
        // outline is left where one cloud overlaps another. The push is a curl,
        // so the gas rolls in on itself instead of smearing one way.
        let drift = vec3<f32>(0.0, -age * 0.22, age * 0.09);
        let shove = clamp(curl3(p * 1.9 + seed + drift) * 0.12,
            vec3<f32>(-0.5), vec3<f32>(0.5));
        let r = length(p + shove * (0.35 + 0.65 * torn));
        // The gas churns as it ages.
        let place = p * 2.6 + shove * 1.4 + seed + drift;
        // The flipbook gives the fire its moving sheets of flame and smoke.
        let uv = clamp(p.xy * 0.5 + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
        let lumps = billow(place) * (0.7 + 0.6 * flipbook(uv, age));
        let fine = abs(noise3(place * 2.9 + vec3<f32>(age * 0.35, -age * 0.6, 0.0)) * 2.0 - 1.0);
        // Nothing this far out can fill the step.
        if (0.86 - r + (lumps - 0.33) * 1.35 + 0.75 < 0.0) {
            k = k + 1u;
            continue;
        }
        let body = 0.86 - r + (lumps - 0.33) * (0.95 + 0.4 * torn) + (fine - 0.45) * (0.25 + 0.65 * torn);
        // It thins to nothing before the sphere the march is held in.
        let density = smoothstep(0.0, 0.32 + 0.34 * torn, body - 0.08 * torn) * opacity
            * (1.0 - smoothstep(0.72, 1.0, length(p)));
        if (density <= 0.002) {
            k = k + 1u;
            continue;
        }
        // Hot in the folds, cooler and sooty on the crests.
        let vein = noise3(place * 1.9 - vec3<f32>(0.0, age * 1.7, 0.0));
        let hot = clamp(heat * (1.35 - r * 0.75) + (vein - 0.5) * 0.7 * heat - lumps * 0.18, 0.0, 1.1);
        let toward = 0.86 - length(p + shove * (0.35 + 0.65 * torn) + sun * 0.22) + (abs(noise3(place + sun * 0.57) * 2.0 - 1.0) - 0.42) * 0.75;
        let shade = clamp(0.72 - toward * 1.5 + (fine - 0.45) * 0.55, 0.08, 1.0);
        // The soot takes the sky, the ground and the sun round it.
        let around = lit_face(normalize(p + shove), i.lights, i.lights2, sun, i.light_colour);
        let smoke = i.colour * (0.22 + 0.95 * shade) * around;
        let thick = 1.0 - exp(-density * step * (5.5 - 2.2 * torn));
        light += clear * (thick * smoke * (1.0 - smoothstep(0.25, 0.6, hot))
            + blackbody(hot + max(0.45 - r, 0.0) * heat * 0.75) * density * step * 2.1);
        clear *= 1.0 - thick;
        if (clear < 0.05) {
            break;
        }
        k = k + 1u;
    }
    return vec4<f32>(light, 1.0 - clear);
}

fn rift(i: Out) -> vec4<f32> {
    let rd = normalize(i.ray);
    let distance = length(i.centre);
    let forward = i.centre / max(distance, 1.0e-4);
    var side = cross(i.up, forward);
    side = side / max(length(side), 1.0e-4);
    let rise = cross(forward, side);
    // Where the ray crosses the plane through the middle, facing the eye.
    let facing = dot(rd, forward);
    if (facing <= 0.05) {
        return vec4<f32>(0.0);
    }
    let q = (rd * (distance / facing) - i.centre) / i.radius;
    var p = vec2<f32>(dot(q, side), dot(q, rise));
    // The far end lies off the middle when the tunnel is seen from its side.
    let lean = vec2<f32>(dot(i.axis, side), dot(i.axis, rise)) * 0.38;
    let raw = length(p);
    p -= lean * max(1.0 - raw, 0.0);
    let t = i.params.x;
    let seed = i.params.y;
    let power = i.params.z;
    let flow = i.params.w;
    let r = length(p);
    let theta = atan2(p.y, p.x);
    let round = vec2<f32>(cos(theta), sin(theta));
    // A torn, working mouth.
    let tear = fbm(vec3<f32>(round * 2.3 + seed, t * 0.45));
    let torn = noise3(vec3<f32>(round * 7.0 + seed, t * 1.3));
    let rn = r / (1.0 + (tear - 0.5) * 0.34 + (torn - 0.5) * 0.09);
    if (rn > 2.25) {
        return vec4<f32>(0.0);
    }
    let tint = i.colour;
    let white = mix(tint, vec3<f32>(1.0), 0.65);
    var light = vec3<f32>(0.0);
    var cover = 0.0;
    if (rn < 1.04) {
        // Down the tunnel: depth grows without bound towards the middle.
        let depth = -log(max(rn, 0.03));
        let twist = theta + depth * 0.55 + t * 0.16 * flow;
        let wrap = vec2<f32>(cos(twist), sin(twist));
        let along = depth * 1.1 - t * 0.75 * flow;
        let cloud = fbm(vec3<f32>(wrap * 2.7 + seed, along * 1.5));
        let fine = noise3(vec3<f32>(wrap * 8.5 - seed, along * 2.2));
        let strand = pow(clamp(1.0 - abs(noise3(vec3<f32>(wrap * 5.0, along * 0.9 + cloud * 2.0)) * 2.0 - 1.0), 0.0, 1.0), 7.0);
        // Dimmer the deeper it runs: a hole, not a disc.
        let fade = exp(-depth * 1.25) + 0.05;
        let wall = smoothstep(0.3, 0.78, cloud);
        light = tint * (wall * wall * 1.25 + strand * 0.8 + 0.03) * fade * (0.6 + 0.8 * fine);
        light += white * strand * strand * fade * 0.55;
        // Rings of compressed space receding down it, closer together with depth.
        let ring = pow(0.5 + 0.5 * sin(depth * 9.0 - t * 5.0 * flow + cloud * 2.6), 6.0);
        light *= 0.55 + 0.9 * ring;
        light += tint * ring * exp(-depth * 0.7) * 0.16;
        // Light from the far side.
        light += white * exp(-rn * rn * 420.0) * 2.4 + tint * exp(-rn * 11.0) * 0.5;
        cover = 1.0 - smoothstep(0.9, 1.04, rn);
    }
    // The rim, where space is bent hardest.
    let edge = (rn - 1.0) / 0.035;
    let broken = 0.35 + 1.3 * smoothstep(0.25, 0.8, fbm(vec3<f32>(round * 3.4, t * 0.9 + seed)));
    light += white * exp(-edge * edge) * broken * 0.85;
    let soft = (rn - 1.0) / 0.16;
    light += tint * exp(-soft * soft) * broken * 0.4;
    if (rn > 0.97) {
        // Matter spiralling at the mouth.
        let out = rn - 1.0;
        let swirl = theta + log(max(rn, 1.0)) * 3.4 - t * 0.35 * flow;
        let wrap = vec2<f32>(cos(swirl), sin(swirl));
        let wisp = fbm(vec3<f32>(wrap * 3.1 + seed, rn * 2.6 + t * 0.5 * flow));
        let thread = pow(clamp(1.0 - abs(wisp * 2.0 - 1.0), 0.0, 1.0), 5.0);
        let falloff = exp(-max(out, 0.0) * 3.1) * (1.0 - smoothstep(1.7, 2.25, rn));
        light += tint * (smoothstep(0.42, 0.82, wisp) * 0.55 + thread * 0.4) * falloff;
    }
    return vec4<f32>(light * power, cover * clamp(power, 0.0, 1.0) * 0.97);
}

fn bolt(i: Out) -> vec4<f32> {
    let a = i.ends.xy;
    let b = i.ends.zw;
    let along = b - a;
    let t = clamp(dot(i.ray.xy - a, along) / max(dot(along, along), 1.0e-4), 0.0, 1.0);
    let d = length(i.ray.xy - a - along * t);
    // One over the depth runs straight across the screen, so the width follows it.
    let inverse = mix(1.0 / i.centre.z, 1.0 / i.axis.z, t);
    let cap = u.viewport.y * 0.5 * 0.03;
    let wide = clamp(i.radius * 0.5 * u.scale.x * inverse * u.viewport.x * 0.5, 0.6, cap);
    let core = 1.0 - smoothstep(wide * 0.35, wide * 0.35 + 1.2, d);
    let glow = exp(-d / (wide * 1.25 + 0.6));
    let light = mix(i.colour, vec3<f32>(1.0), 0.7) * core + i.colour * glow * 0.42;
    return vec4<f32>(light * i.params.z, 0.0);
}

fn glow(i: Out) -> vec4<f32> {
    let rd = normalize(i.ray);
    let miss = length(cross(i.centre, rd)) / i.radius;
    if (miss >= 1.0 || dot(i.centre, rd) < 0.0) {
        return vec4<f32>(0.0);
    }
    var amount: f32;
    if (i.params.w > 0.0) {
        // A thin shell: brightest at its limb, where the eye looks along it.
        let edge = (miss - i.params.w) / 0.05;
        amount = exp(-edge * edge) + 0.12 * smoothstep(0.0, 1.0, miss / i.params.w) * step(miss, i.params.w);
        amount *= 1.0 - smoothstep(0.9, 1.0, miss);
    } else {
        let fall = 1.0 - miss;
        amount = fall * fall * fall * 0.55 + exp(-miss * miss * 90.0);
    }
    return vec4<f32>(i.colour * amount * i.params.z, 0.0);
}

fn puff(i: Out) -> vec4<f32> {
    let rd = normalize(i.ray);
    let along = dot(i.centre, rd);
    if (along <= 0.0) {
        return vec4<f32>(0.0);
    }
    let off = (rd * along - i.centre) / i.radius;
    let miss = length(off);
    if (miss >= 1.0) {
        return vec4<f32>(0.0);
    }
    let seed = i.params.y;
    // Swirl the lumps on a curl, so neighbouring puffs roll differently.
    let swirl = select(
        vec3<f32>(0.0),
        curl3(off * 2.1 + vec3<f32>(seed * 0.37, i.params.x * 0.25, seed * 0.11)) * 0.12,
        i.quality > 0.3,
    );
    let uv = clamp(off.xy * 0.5 + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
    let lumps = billow(
        off * 2.4 + swirl + vec3<f32>(seed * 0.37, i.params.x * 0.2, seed * 0.11),
    ) * (0.7 + 0.6 * flipbook(uv, i.params.x));
    let alpha = smoothstep(0.0, 0.55, 1.0 - miss + (lumps - 0.45) * 0.9) * i.params.w
        * (1.0 - smoothstep(0.78, 1.0, miss));
    // Lit from the sun's side, and by the sky and ground round it.
    let normal = normalize(off - rd * sqrt(max(1.0 - miss * miss, 0.0)));
    let lit = max(
        lit_face(normal, i.lights, i.lights2, i.axis, i.light_colour)
            + (lumps - 0.4) * 0.4,
        vec3<f32>(0.0),
    );
    return vec4<f32>(i.colour * lit * alpha, alpha);
}

@fragment
fn fs_volume(i: Out) -> @location(0) vec4<f32> {
    let kind = i32(i.kind + 0.5);
    switch kind {
        case 0: { return fire(i); }
        case 1: { return rift(i); }
        case 2: { return bolt(i); }
        case 3, 5: { return glow(i); }
        default: { return puff(i); }
    }
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn six_way_favours_the_sky_above_and_the_ground_below() {
        let (lights, lights2, _) = six_way(
            [0.0, 1.0, 0.0],
            [1.0, 0.95, 0.85],
            [0.4, 0.45, 0.55],
            [0.1, 0.08, 0.06],
        );
        assert!(lights[2] > lights[3], "up {} down {}", lights[2], lights[3]);
        assert!(lights[2] > lights[0], "up {} side {}", lights[2], lights[0]);
        assert!(lights2[2] > 0.0, "ambient {}", lights2[2]);
    }

    #[test]
    fn six_way_brightens_the_way_the_sun_faces() {
        let (lights, _, _) = six_way([1.0, 0.0, 0.0], [1.0; 3], [0.2; 3], [0.1; 3]);
        assert!(
            lights[0] > lights[1],
            "sun side {} away {}",
            lights[0],
            lights[1]
        );
    }

    #[test]
    fn the_fire_flipbook_has_different_frames_with_smoke_and_clear_air() {
        let frames = flipbook();
        let frame = (FLIPBOOK_SIZE * FLIPBOOK_SIZE * 4) as usize;
        assert_eq!(frames.len(), frame * FLIPBOOK_FRAMES as usize);
        assert_ne!(frames[..frame], frames[frame..frame * 2], "frames move");
        assert!(frames.chunks(4).any(|p| p[3] > 128), "some thick smoke");
        assert!(frames.chunks(4).any(|p| p[3] == 0), "and clear air");
    }

    #[test]
    fn a_volume_takes_its_six_way_light_and_keeps_a_default() {
        let mut volume = Volume {
            axis: [0.0, 1.0, 0.0],
            ..Volume::default()
        };
        volume.lit_by([1.0, 0.9, 0.8], [0.4, 0.45, 0.5], [0.1, 0.08, 0.06]);
        assert!(volume.lights2[2] > 0.0);
        assert_eq!(Volume::default().lights, [0.0; 4]);
    }
}
