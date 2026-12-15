//! Port extension (rendering mode Hardware): the 320x200 frame scaled by the GPU.
//!
//! The game still draws its authoritative 320x200 frame in software and still hands it to
//! [`crate::display`]. In Hardware mode the window gets a `wgpu` surface instead of
//! minifb's CPU copy, the frame is uploaded as a texture and a fragment shader scales it into
//! the rectangle `display::fit_rect` chooses. So the fit, the 4:3 pixel aspect, the black bars
//! and the mouse mapping are exactly the CPU presenter's; only the filtering changes, and it
//! happens on the GPU at the window's own resolution instead of the CPU.
//!
//! | Filter | Shader |
//! |---|---|
//! | Nearest | integer sampling, bit-identical to the CPU scaler |
//! | Linear | the sampler's bilinear |
//! | xBRZ 2x, Scale2x | the CPU upscaler, then sharp bilinear to the window |
//! | Sharp | sharp bilinear: crisp pixels at any scale, no shimmer at a fractional one |
//! | Smooth | Catmull-Rom bicubic |
//! | CRT | sharp across each line, a beam per row, an aperture mask, a light vignette |
//!
//! The optional scanline effect also runs on the GPU, per logical row rather than per window
//! row. Nothing here reads or changes the simulation, a save or a capture byte; if the GPU,
//! the driver or the surface is unavailable the window silently keeps the CPU presenter.

use crate::display::{DisplaySettings, Filter, Rect};
use crate::filters::{scale2x, xbrz_2x};
use crate::indexed::{LOGICAL_HEIGHT, LOGICAL_WIDTH};
use ffe_render::wgpu;

const SHADER_SOURCE: &str = include_str!("gpu.wgsl");

/// The picture format: the frame's packed `0x00RRGGBB` words, little-endian, are B, G, R, 0.
const TEXTURE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

/// How strong the CRT filter's scanlines are, whatever the scanline option says.
pub const CRT_SCANLINES: f32 = 0.75;
/// The CRT filter's aperture-mask and vignette strengths.
const CRT_MASK: f32 = 0.15;
const CRT_VIGNETTE: f32 = 0.12;

/// The shader's filter, numbered as `MODE_*` in `gpu.wgsl`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shader {
    Nearest = 0,
    Linear = 1,
    Sharp = 2,
    Bicubic = 3,
}

/// The CPU upscaler run on the frame before it becomes the texture.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Prefilter {
    None,
    Xbrz,
    Scale2x,
}

/// What one frame needs for the chosen display settings.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Plan {
    pub prefilter: Prefilter,
    pub shader: Shader,
    /// The CRT look (scanlines, aperture mask, vignette), from the scanlines option.
    pub crt: bool,
}

/// Map the display settings to the GPU's filter.
pub fn plan(settings: &DisplaySettings) -> Plan {
    let (prefilter, shader) = match settings.filter {
        Filter::Nearest => (Prefilter::None, Shader::Nearest),
        Filter::Linear => (Prefilter::None, Shader::Linear),
        Filter::XbrzX2 => (Prefilter::Xbrz, Shader::Sharp),
        Filter::Scale2x => (Prefilter::Scale2x, Shader::Sharp),
        Filter::Sharp => (Prefilter::None, Shader::Sharp),
        Filter::Bicubic => (Prefilter::None, Shader::Bicubic),
    };
    Plan {
        prefilter,
        shader,
        crt: settings.scanlines,
    }
}

impl Plan {
    /// The texture's pixels and size for `logical`: the frame itself, or the CPU upscaler's.
    fn frame<'a>(&self, logical: &'a [u32]) -> (std::borrow::Cow<'a, [u32]>, (u32, u32)) {
        use std::borrow::Cow;
        let (width, height) = (LOGICAL_WIDTH as u32, LOGICAL_HEIGHT as u32);
        match self.prefilter {
            Prefilter::None => (Cow::Borrowed(logical), (width, height)),
            Prefilter::Xbrz => (Cow::Owned(xbrz_2x(logical)), (width * 2, height * 2)),
            Prefilter::Scale2x => (Cow::Owned(scale2x(logical)), (width * 2, height * 2)),
        }
    }
}

/// The shader's uniform block, laid out as `Params` in `gpu.wgsl` (64 bytes).
fn params_bytes(
    rect: Rect,
    surface: (u32, u32),
    texture: (u32, u32),
    plan: Plan,
    srgb_surface: bool,
) -> [u8; 64] {
    let crt = plan.crt;
    let words: [u32; 8] = [
        rect.x as u32,
        rect.y as u32,
        rect.width as u32,
        rect.height as u32,
        texture.0,
        texture.1,
        LOGICAL_HEIGHT as u32,
        plan.shader as u32,
    ];
    let floats: [f32; 8] = [
        if crt { CRT_SCANLINES } else { 0.0 },
        if srgb_surface { 1.0 } else { 0.0 },
        if crt { CRT_MASK } else { 0.0 },
        if crt { CRT_VIGNETTE } else { 0.0 },
        surface.0 as f32,
        surface.1 as f32,
        0.0,
        0.0,
    ];
    let mut bytes = [0u8; 64];
    for (slot, word) in bytes[..32].chunks_exact_mut(4).zip(words) {
        slot.copy_from_slice(&word.to_le_bytes());
    }
    for (slot, float) in bytes[32..].chunks_exact_mut(4).zip(floats) {
        slot.copy_from_slice(&float.to_le_bytes());
    }
    bytes
}

/// The GPU objects that draw one frame into any colour target of [`TEXTURE_FORMAT`]'s family.
struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    picture: Option<Picture>,
    scratch: Vec<u8>,
}

struct Picture {
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    size: (u32, u32),
}

impl Renderer {
    fn new(device: wgpu::Device, queue: wgpu::Queue, target: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ffe presenter"),
            source: wgpu::ShaderSource::Wgsl(SHADER_SOURCE.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ffe presenter bindings"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ffe presenter pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ffe presenter pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ffe presenter parameters"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ffe presenter sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        Self {
            device,
            queue,
            pipeline,
            layout,
            uniform,
            sampler,
            picture: None,
            scratch: Vec::new(),
        }
    }

    /// Make `pixels` (`size.0` x `size.1` packed `0x00RRGGBB` words) the picture to draw.
    fn upload(&mut self, pixels: &[u32], size: (u32, u32)) {
        if self.picture.as_ref().map(|picture| picture.size) != Some(size) {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("ffe frame"),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TEXTURE_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ffe presenter bind group"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            self.picture = Some(Picture {
                texture,
                bind_group,
                size,
            });
        }
        let Some(picture) = self.picture.as_ref() else {
            return;
        };
        self.scratch.clear();
        self.scratch
            .extend(pixels.iter().flat_map(|pixel| pixel.to_le_bytes()));
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &picture.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &self.scratch,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.0 * 4),
                rows_per_image: Some(size.1),
            },
            wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Clear `target` to black and draw the uploaded picture into `rect`.
    fn draw(
        &mut self,
        target: &wgpu::TextureView,
        surface: (u32, u32),
        rect: Rect,
        plan: Plan,
        srgb_surface: bool,
    ) {
        let Some(picture) = self.picture.as_ref() else {
            return;
        };
        let bytes = params_bytes(rect, surface, picture.size, plan, srgb_surface);
        self.queue.write_buffer(&self.uniform, 0, &bytes);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("ffe presenter"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ffe presenter pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    resolve_target: None,
                    depth_slice: None,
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
            if rect.width > 0 && rect.height > 0 {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &picture.bind_group, &[]);
                pass.draw(0..6, 0..1);
            }
        }
        self.queue.submit(Some(encoder.finish()));
    }
}

/// An adapter and device, from `instance`, that can draw to `surface` when there is one.
fn open_device(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), String> {
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        // A 2D blit: the low-power GPU is plenty and keeps a laptop's discrete one asleep.
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: surface,
        force_fallback_adapter: false,
        ..Default::default()
    }))
    .map_err(|error| format!("no graphics adapter is available: {error}"))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("ffe presenter device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .map_err(|error| format!("cannot open the graphics device: {error}"))?;
    Ok((adapter, device, queue))
}

/// The window's GPU presenter: a surface on the window and the renderer that draws to it.
///
/// The surface is declared first so it is dropped before the device and, because the
/// `GameWindow` owns this value before its window, before the window it draws to.
pub struct GpuPresenter {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    srgb_surface: bool,
    size: (u32, u32),
    adapter_name: String,
    lost: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl GpuPresenter {
    /// Open the GPU for `window`, which must outlive the returned presenter.
    pub fn new<W>(window: &W, size: (usize, usize)) -> Result<Self, String>
    where
        W: wgpu::rwh::HasWindowHandle + wgpu::rwh::HasDisplayHandle,
    {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        // SAFETY: the handles are the window's own and stay valid while it exists. The caller
        // keeps this presenter inside the `GameWindow` ahead of the window, so the surface is
        // dropped first; and it is only used from the thread that owns the window.
        let surface = unsafe {
            let target = wgpu::SurfaceTargetUnsafe::from_window(window)
                .map_err(|error| format!("the window has no usable handle: {error}"))?;
            instance.create_surface_unsafe(target)
        }
        .map_err(|error| format!("cannot create the drawing surface: {error}"))?;
        let (adapter, device, queue) = open_device(&instance, Some(&surface))?;
        let capabilities = surface.get_capabilities(&adapter);
        // Plain (non-sRGB) values, so Nearest reproduces the CPU scaler exactly; an sRGB-only
        // surface is handled in the shader.
        let format = capabilities
            .formats
            .iter()
            .copied()
            .find(|format| !format.is_srgb())
            .or_else(|| capabilities.formats.first().copied())
            .ok_or("the surface reports no pixel format")?;
        let alpha_mode = capabilities
            .alpha_modes
            .first()
            .copied()
            .unwrap_or(wgpu::CompositeAlphaMode::Auto);
        let size = (size.0.max(1) as u32, size.1.max(1) as u32);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.0,
            height: size.1,
            present_mode: wgpu::PresentMode::AutoVsync,
            color_space: wgpu::SurfaceColorSpace::Auto,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: vec![],
        };
        surface.configure(&device, &config);
        Ok(Self {
            lost: ffe_render::watch_for_loss(&device),
            surface,
            srgb_surface: format.is_srgb(),
            config,
            renderer: Renderer::new(device, queue, format),
            size,
            adapter_name: adapter.get_info().name,
        })
    }

    /// The device is gone: this presenter can show nothing more.
    pub fn lost(&self) -> bool {
        self.lost.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The adapter in use, for the log.
    pub fn adapter_name(&self) -> &str {
        &self.adapter_name
    }

    /// Scale `logical` into a window of `window` pixels and show it. `Ok(false)` means the
    /// frame was skipped (a minimised window or a surface that needed rebuilding).
    pub fn present(
        &mut self,
        logical: &[u32],
        settings: &DisplaySettings,
        window: (usize, usize),
    ) -> Result<bool, String> {
        if window.0 == 0 || window.1 == 0 || logical.len() < LOGICAL_WIDTH * LOGICAL_HEIGHT {
            return Ok(false);
        }
        let size = (window.0 as u32, window.1 as u32);
        if size != self.size {
            self.config.width = size.0;
            self.config.height = size.1;
            self.surface.configure(&self.renderer.device, &self.config);
            self.size = size;
        }
        let plan = plan(settings);
        let (pixels, texture_size) = plan.frame(logical);
        self.renderer.upload(&pixels, texture_size);
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            _ => {
                // Outdated, lost or timed out: rebuild the swap chain and try next frame.
                self.surface.configure(&self.renderer.device, &self.config);
                return Ok(false);
            }
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        self.renderer.draw(
            &view,
            self.size,
            settings.rect(window),
            plan,
            self.srgb_surface,
        );
        self.renderer.queue.present(frame);
        Ok(true)
    }
}

/// A GPU with no window, for captures and tests: it draws into an offscreen texture and reads
/// the pixels back in the same `0x00RRGGBB` form as `display::compose`.
pub struct OffscreenGpu {
    renderer: Renderer,
    adapter_name: String,
}

impl OffscreenGpu {
    /// Open a GPU, or say why there is none.
    pub fn new() -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let (adapter, device, queue) = open_device(&instance, None)?;
        Ok(Self {
            adapter_name: adapter.get_info().name,
            renderer: Renderer::new(device, queue, TEXTURE_FORMAT),
        })
    }

    pub fn adapter_name(&self) -> &str {
        &self.adapter_name
    }

    /// The frame as the GPU presenter would show it in a `size` window.
    pub fn render(
        &mut self,
        logical: &[u32],
        settings: &DisplaySettings,
        size: (usize, usize),
    ) -> Result<Vec<u32>, String> {
        let (width, height) = (size.0 as u32, size.1 as u32);
        if width == 0 || height == 0 || logical.len() < LOGICAL_WIDTH * LOGICAL_HEIGHT {
            return Err("nothing to render".to_owned());
        }
        let plan = plan(settings);
        let (pixels, texture_size) = plan.frame(logical);
        self.renderer.upload(&pixels, texture_size);
        let device = &self.renderer.device;
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ffe offscreen target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TEXTURE_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        self.renderer
            .draw(&view, (width, height), settings.rect(size), plan, false);

        // Rows in a texture-to-buffer copy start on 256-byte boundaries.
        let row_bytes = width * 4;
        let padded = row_bytes.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let device = &self.renderer.device;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ffe offscreen readback"),
            size: u64::from(padded) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("ffe offscreen copy"),
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.renderer.queue.submit(Some(encoder.finish()));
        let (sender, receiver) = std::sync::mpsc::channel();
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = sender.send(result);
            });
        self.renderer
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| format!("the GPU did not finish the frame: {error}"))?;
        receiver
            .recv()
            .map_err(|_| "the GPU readback was dropped".to_owned())?
            .map_err(|error| format!("cannot read the GPU frame back: {error}"))?;
        let mapped = readback
            .slice(..)
            .get_mapped_range()
            .map_err(|error| format!("cannot read the GPU frame back: {error}"))?;
        let mut out = Vec::with_capacity((width * height) as usize);
        for row in mapped.chunks_exact(padded as usize).take(height as usize) {
            out.extend(
                row[..row_bytes as usize]
                    .chunks_exact(4)
                    .map(|px| u32::from_le_bytes([px[0], px[1], px[2], 0])),
            );
        }
        drop(mapped);
        readback.unmap();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::{compose, DisplaySettings};

    fn settings(filter: Filter) -> DisplaySettings {
        DisplaySettings {
            filter,
            ..DisplaySettings::default()
        }
    }

    /// A frame with every pixel different and hard edges, so a wrong texel shows.
    fn test_frame() -> Vec<u32> {
        (0..LOGICAL_WIDTH * LOGICAL_HEIGHT)
            .map(|index| {
                let (x, y) = (index % LOGICAL_WIDTH, index / LOGICAL_WIDTH);
                let r = (x * 255 / (LOGICAL_WIDTH - 1)) as u32;
                let g = (y * 255 / (LOGICAL_HEIGHT - 1)) as u32;
                let b = if (x / 8 + y / 8) % 2 == 0 { 0xff } else { 0x10 };
                (r << 16) | (g << 8) | b
            })
            .collect()
    }

    #[test]
    fn each_filter_maps_to_one_shader() {
        let shader = |filter| plan(&settings(filter)).shader;
        assert_eq!(shader(Filter::Nearest), Shader::Nearest);
        assert_eq!(shader(Filter::Linear), Shader::Linear);
        assert_eq!(shader(Filter::Sharp), Shader::Sharp);
        assert_eq!(shader(Filter::Bicubic), Shader::Bicubic);
        // The CPU upscalers run first, then the window scaling is sharp bilinear.
        let xbrz = plan(&settings(Filter::XbrzX2));
        assert_eq!(
            (xbrz.prefilter, xbrz.shader),
            (Prefilter::Xbrz, Shader::Sharp)
        );
        let scale = plan(&settings(Filter::Scale2x));
        assert_eq!(
            (scale.prefilter, scale.shader),
            (Prefilter::Scale2x, Shader::Sharp)
        );
    }

    #[test]
    fn the_scanlines_option_turns_the_crt_look_on_over_any_filter() {
        for filter in [
            Filter::Nearest,
            Filter::Linear,
            Filter::Sharp,
            Filter::XbrzX2,
        ] {
            let mut s = settings(filter);
            assert!(!plan(&s).crt, "{filter:?}");
            s.scanlines = true;
            let on = plan(&s);
            assert!(on.crt, "{filter:?}");
            // The filter underneath is unchanged.
            assert_eq!(on.shader, plan(&settings(filter)).shader, "{filter:?}");
        }
    }

    #[test]
    fn the_upscalers_give_the_texture_twice_the_size() {
        let frame = test_frame();
        let plain = plan(&settings(Filter::Sharp));
        assert_eq!(plain.frame(&frame).1, (320, 200));
        let xbrz = plan(&settings(Filter::XbrzX2));
        let (pixels, size) = xbrz.frame(&frame);
        assert_eq!(size, (640, 400));
        assert_eq!(pixels.len(), 640 * 400);
    }

    #[test]
    fn the_uniform_block_matches_the_shader_layout() {
        let rect = Rect {
            x: 320,
            y: 60,
            width: 1280,
            height: 960,
        };
        let plan = plan(&DisplaySettings {
            scanlines: true,
            ..settings(Filter::Sharp)
        });
        let bytes = params_bytes(rect, (1920, 1080), (320, 200), plan, true);
        let word =
            |index: usize| u32::from_le_bytes(bytes[index * 4..index * 4 + 4].try_into().unwrap());
        let float = |index: usize| f32::from_bits(word(index));
        assert_eq!([word(0), word(1), word(2), word(3)], [320, 60, 1280, 960]);
        assert_eq!([word(4), word(5), word(6), word(7)], [320, 200, 200, 2]);
        assert_eq!(float(8), CRT_SCANLINES);
        assert_eq!(float(9), 1.0);
        assert_eq!(float(10), CRT_MASK);
        assert_eq!(float(11), CRT_VIGNETTE);
        assert_eq!([float(12), float(13)], [1920.0, 1080.0]);
    }

    /// The tests below need a GPU (a hardware or software adapter); on a machine without one
    /// they say so and pass, since the CPU presenter is the supported fallback.
    fn gpu() -> Option<OffscreenGpu> {
        match OffscreenGpu::new() {
            Ok(gpu) => Some(gpu),
            Err(why) => {
                eprintln!("skipped: {why}");
                None
            }
        }
    }

    #[test]
    fn the_nearest_shader_matches_the_cpu_scaler_bit_for_bit() {
        let Some(mut gpu) = gpu() else { return };
        let frame = test_frame();
        // An integer fit with bars, a fractional fit, and a window smaller than the frame.
        for size in [(1280, 960), (1920, 1080), (1000, 700), (300, 200)] {
            for fit in [
                crate::display::FitMode::PixelPerfect,
                crate::display::FitMode::FillWindow,
            ] {
                let settings = DisplaySettings {
                    fit,
                    ..DisplaySettings::default()
                };
                let mut expected = Vec::new();
                compose(&frame, &settings, size.0, size.1, &mut expected);
                let got = gpu.render(&frame, &settings, size).unwrap();
                assert_eq!(got.len(), expected.len());
                let wrong = got.iter().zip(&expected).filter(|(a, b)| a != b).count();
                assert_eq!(wrong, 0, "{size:?} {fit:?} on {}", gpu.adapter_name());
            }
        }
    }

    #[test]
    fn every_filter_draws_inside_the_rectangle_and_leaves_the_bars_black() {
        let Some(mut gpu) = gpu() else { return };
        let frame = test_frame();
        let size = (1920, 1080);
        for filter in [
            Filter::Nearest,
            Filter::Linear,
            Filter::XbrzX2,
            Filter::Scale2x,
            Filter::Sharp,
            Filter::Bicubic,
        ] {
            let settings = settings(filter);
            let rect = settings.rect(size);
            let got = gpu.render(&frame, &settings, size).unwrap();
            let mut lit = 0usize;
            for (index, pixel) in got.iter().enumerate() {
                let (x, y) = (index % size.0, index / size.0);
                let inside = x >= rect.x
                    && x < rect.x + rect.width
                    && y >= rect.y
                    && y < rect.y + rect.height;
                if !inside {
                    assert_eq!(*pixel, 0, "{filter:?} drew outside the picture at {x},{y}");
                } else if *pixel != 0 {
                    lit += 1;
                }
            }
            assert!(
                lit > rect.width * rect.height / 2,
                "{filter:?} drew too little"
            );
        }
    }

    #[test]
    fn the_crt_look_darkens_between_rows_and_leaves_row_centres_bright() {
        let Some(mut gpu) = gpu() else { return };
        // A white frame at an exact 4x (wide pixels): logical row k is output rows 4k..4k+3.
        let frame = vec![0x00ff_ffffu32; LOGICAL_WIDTH * LOGICAL_HEIGHT];
        let size = (1280, 800);
        let base = DisplaySettings {
            aspect: crate::display::PixelAspect::Wide,
            ..settings(Filter::Nearest)
        };
        let flat = gpu.render(&frame, &base, size).unwrap();
        assert!(flat.iter().all(|pixel| *pixel == 0x00ff_ffff));
        let crt = DisplaySettings {
            scanlines: true,
            ..base
        };
        let got = gpu.render(&frame, &crt, size).unwrap();
        let green = |x: usize, y: usize| (got[y * size.0 + x] >> 8) & 0xff;
        // A column whose phosphor triad dims green, so the beam shows (a boosted column clips).
        let x = 639;
        assert_eq!(x % 3, 0);
        for row in [10usize, 50, 120] {
            let top = green(x, row * 4);
            let middle = green(x, row * 4 + 1).max(green(x, row * 4 + 2));
            let bottom = green(x, row * 4 + 3);
            assert!(
                top < middle && bottom < middle,
                "row {row}: {top} {middle} {bottom}"
            );
        }
    }

    #[test]
    fn sharp_scaling_keeps_flat_cores_and_smooths_only_the_seams() {
        let Some(mut gpu) = gpu() else { return };
        // Two flat halves, black and white, scaled by a fraction into the window.
        let frame: Vec<u32> = (0..LOGICAL_WIDTH * LOGICAL_HEIGHT)
            .map(|i| {
                if i % LOGICAL_WIDTH < 160 {
                    0
                } else {
                    0x00ff_ffff
                }
            })
            .collect();
        let settings = DisplaySettings {
            fit: crate::display::FitMode::FillWindow,
            ..settings(Filter::Sharp)
        };
        let size = (481, 361); // 1.503x: the seam falls mid-pixel
        let got = gpu.render(&frame, &settings, size).unwrap();
        let row = &got[180 * size.0..181 * size.0];
        // Far from the seam the pixels are pure; only the few pixels at 240 are in between.
        assert_eq!(row[100], 0);
        assert_eq!(row[400], 0x00ff_ffff);
        let mixed = row
            .iter()
            .filter(|p| **p != 0 && **p != 0x00ff_ffff)
            .count();
        assert!((1..=3).contains(&mixed), "{mixed} blended pixels");
    }
}
