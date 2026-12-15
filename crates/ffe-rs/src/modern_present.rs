//! Direct presentation for Modern game screens.

use crate::display::{Rect, WORLD_MASK_BIT};
use crate::enhancements::holographic_video::{render::HologramPass, Hologram};
use crate::indexed::{LOGICAL_HEIGHT, LOGICAL_WIDTH};
use crate::modern::{ModernRenderer, PANEL_TOP};
use crate::modern3d::World;
use crate::modern_panel::{Dashboard, ModernPanel};
use ffe_render::{wgpu, Renderer};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;
const SAMPLE: wgpu::TextureUsages = wgpu::TextureUsages::TEXTURE_BINDING;
const UPLOAD: wgpu::TextureUsages = SAMPLE.union(wgpu::TextureUsages::COPY_DST);
const DRAW: wgpu::TextureUsages = SAMPLE.union(wgpu::TextureUsages::RENDER_ATTACHMENT);

struct Image {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

impl Image {
    fn new(device: &wgpu::Device, size: [usize; 2], usage: wgpu::TextureUsages) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Modern compositor image"),
            size: wgpu::Extent3d {
                width: size[0] as u32,
                height: size[1] as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        Self { texture, view }
    }

    fn write(&self, queue: &wgpu::Queue, pixels: &[u32]) {
        let size = self.texture.size();
        queue.write_texture(
            self.texture.as_image_copy(),
            bytemuck::cast_slice(pixels),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.width * 4),
                rows_per_image: None,
            },
            size,
        );
    }
}

/// Prevent minifb's default WM_CLOSE handler from destroying the HWND while Vulkan owns a
/// surface. Suppress the GDI paint path while the swapchain is presenting.
pub(crate) struct WindowMessages {
    hwnd: winapi::shared::windef::HWND,
    state: Box<MessageState>,
}

#[derive(Default)]
struct MessageState {
    closing: std::cell::Cell<bool>,
    direct: std::cell::Cell<bool>,
    graphics_press: std::cell::Cell<Option<minifb::Key>>,
    left_press: std::cell::Cell<Option<(i16, i16)>>,
}

impl WindowMessages {
    pub(crate) fn install(window: &minifb::Window) -> Result<Self, String> {
        let hwnd = window.get_window_handle().cast();
        let state = Box::<MessageState>::default();
        // SAFETY: The state has a stable address until the subclass is removed on this thread.
        let installed = unsafe {
            winapi::um::commctrl::SetWindowSubclass(
                hwnd,
                Some(window_message),
                1,
                &*state as *const MessageState as usize,
            )
        };
        if installed == 0 {
            return Err("could not attach the Vulkan window message handler".to_owned());
        }
        Ok(Self { hwnd, state })
    }

    pub(crate) fn is_closing(&self) -> bool {
        self.state.closing.get()
    }

    pub(crate) fn set_direct(&self, direct: bool) {
        self.state.direct.set(direct);
    }

    pub(crate) fn take_graphics_press(&self) -> Option<minifb::Key> {
        self.state.graphics_press.take()
    }

    pub(crate) fn take_left_press(&self) -> Option<(i16, i16)> {
        self.state.left_press.take()
    }
}

impl Drop for WindowMessages {
    fn drop(&mut self) {
        // SAFETY: The owner drops this guard before the window and the boxed state is still live.
        unsafe {
            winapi::um::commctrl::RemoveWindowSubclass(self.hwnd, Some(window_message), 1);
        }
    }
}

unsafe extern "system" fn window_message(
    hwnd: winapi::shared::windef::HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
    _id: usize,
    data: usize,
) -> isize {
    use winapi::um::{commctrl::DefSubclassProc, winuser::*};
    // SAFETY: SetWindowSubclass receives the address of the state owned by WindowMessages.
    let state = unsafe { &*(data as *const MessageState) };
    // A complete tap can land between two input snapshots, especially while
    // Vulkan is presenting. Keep the actual key-down edge until capture.
    if matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN) && lparam & (1 << 30) == 0 {
        if wparam == VK_HOME as usize {
            state.graphics_press.set(Some(minifb::Key::Home));
        } else if wparam == usize::from(b'G') && unsafe { GetKeyState(VK_CONTROL) } < 0 {
            state.graphics_press.set(Some(minifb::Key::G));
        }
    }
    if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
        state
            .left_press
            .set(Some((lparam as i16, (lparam >> 16) as i16)));
    }
    match msg {
        WM_CLOSE => {
            state.closing.set(true);
            0
        }
        WM_ERASEBKGND if state.direct.get() => 1,
        WM_PAINT if state.direct.get() => {
            // SAFETY: The subclass receives a live HWND. There is no GDI frame to paint.
            unsafe {
                ValidateRect(hwnd, std::ptr::null());
            }
            0
        }
        // SAFETY: Forward unchanged parameters to the next handler in the subclass chain.
        _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
    }
}

pub(crate) struct WindowSurface {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    compose: wgpu::RenderPipeline,
    upscale: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    logical: Image,
    scaled: [Image; 2],
    scale_groups: [wgpu::BindGroup; 2],
    overlay: Image,
    parameters: wgpu::Buffer,
    empty: Image,
    art: [Option<(u64, Image)>; 2],
    mask: Vec<u32>,
    layer: Vec<u32>,
    /// `enhancement-28`'s pass, made when a video is first projected.
    hologram: Option<HologramPass>,
}

pub(crate) enum Frame {
    Draw(wgpu::SurfaceTexture),
    Retry,
    Recreate,
}

impl WindowSurface {
    /// The owner must drop this surface before destroying its native window.
    pub(crate) unsafe fn new(
        renderer: &Renderer,
        window: &minifb::Window,
        size: (usize, usize),
    ) -> Result<Self, String> {
        use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
        let handle = window.window_handle().map_err(|error| error.to_string())?;
        let display = window.display_handle().map_err(|error| error.to_string())?;
        // SAFETY: The caller owns the window and guarantees the handle outlives this surface.
        let surface = unsafe {
            renderer
                .instance()
                .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                    raw_display_handle: Some(display.as_raw()),
                    raw_window_handle: handle.as_raw(),
                })
        }
        .map_err(|error| error.to_string())?;
        let device = renderer.device();
        let adapter = renderer.adapter_handle();
        let mut config = surface
            .get_default_config(adapter, size.0 as u32, size.1 as u32)
            .ok_or("Vulkan adapter cannot present to the game window")?;
        let formats = surface.get_capabilities(adapter).formats;
        config.format = formats
            .iter()
            .find(|format| !format.is_srgb())
            .copied()
            .unwrap_or(config.format);
        config.present_mode = wgpu::PresentMode::Fifo;
        config.desired_maximum_frame_latency = 2;
        surface.configure(device, &config);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Modern window compositor"),
            source: wgpu::ShaderSource::Wgsl(include_str!("modern_present.wgsl").into()),
        });
        let pipeline = |fragment, format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fragment),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("fullscreen"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    targets: &[Some(format.into())],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let compose = pipeline("compose", config.format);
        let upscale = pipeline("upscale", FORMAT);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let logical = Image::new(device, [LOGICAL_WIDTH, LOGICAL_HEIGHT], UPLOAD);
        let scaled =
            [2, 4].map(|n| Image::new(device, [LOGICAL_WIDTH * n, LOGICAL_HEIGHT * n], DRAW));
        let scale_groups = [&logical, &scaled[0]].map(|source| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Scale2x source"),
                layout: &upscale.get_bind_group_layout(0),
                entries: &[binding(0, &source.view)],
            })
        });
        let empty = Image::new(device, [1, 1], SAMPLE);
        Ok(Self {
            surface,
            config,
            compose,
            upscale,
            sampler,
            logical,
            scaled,
            scale_groups,
            overlay: Image::new(device, [1, 1], UPLOAD),
            parameters: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Modern presentation layout"),
                size: 48,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            empty,
            art: [None, None],
            mask: Vec::new(),
            layer: Vec::new(),
            hologram: None,
        })
    }

    pub(crate) fn acquire(&mut self, device: &wgpu::Device, size: (usize, usize)) -> Frame {
        if (self.config.width, self.config.height) != (size.0 as u32, size.1 as u32) {
            self.config.width = size.0 as u32;
            self.config.height = size.1 as u32;
            self.surface.configure(device, &self.config);
        }
        match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => Frame::Draw(frame),
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                // Finish this frame, then reconfigure on the next acquisition.
                self.config.width = 0;
                Frame::Draw(frame)
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.config.width = 0;
                Frame::Retry
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                Frame::Retry
            }
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Validation => {
                Frame::Recreate
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw(
        &mut self,
        renderer: &Renderer,
        frame: wgpu::SurfaceTexture,
        scene: Option<(&World, &(wgpu::TextureView, f32))>,
        banner: Option<&wgpu::TextureView>,
        logical: &[u32],
        rect: Rect,
        modern: &mut ModernRenderer,
        dashboard: Option<(&ModernPanel, &Dashboard)>,
        video: Option<&Hologram>,
    ) {
        let device = renderer.device();
        let queue = renderer.queue();
        let rows = scene.map_or(0, |(world, _)| world.rows());
        let view_height = rect.height * rows / LOGICAL_HEIGHT;
        let view_pixels = rows * LOGICAL_WIDTH;
        modern.prepare_text(logical);
        self.mask.clear();
        self.mask.extend(
            modern
                .frame(logical)
                .iter()
                .take(LOGICAL_WIDTH * LOGICAL_HEIGHT)
                .map(|pixel| pixel & 0xffffff),
        );
        if let Some((world, _)) = scene {
            for (index, pixel) in self.mask[..view_pixels].iter_mut().enumerate() {
                if (!world.ship_preview
                    || world.preview_contains(index % LOGICAL_WIDTH, index / LOGICAL_WIDTH))
                    && (*pixel == world.snapshot[index]
                        || world.crisp.get(index) == Some(&Some(*pixel)))
                {
                    *pixel |= WORLD_MASK_BIT;
                }
            }
        }

        let mut bands = [[0; 2]; 2];
        for (index, top) in [0, PANEL_TOP].into_iter().enumerate() {
            if let Some((id, band, original, fitted)) = modern.live_backdrop(top, logical, rect) {
                if band.is_empty() {
                    continue;
                }
                let offset = top * LOGICAL_WIDTH;
                for ((mask, &shown), &base) in self.mask[offset..]
                    .iter_mut()
                    .zip(&logical[offset..])
                    .zip(original)
                {
                    if shown == base {
                        *mask |= WORLD_MASK_BIT << (index + 1);
                    }
                }
                if self.art[index]
                    .as_ref()
                    .is_none_or(|(cached, _)| *cached != id)
                {
                    let image = Image::new(device, [rect.width, band.len()], UPLOAD);
                    image.write(queue, fitted);
                    self.art[index] = Some((id, image));
                }
                bands[index] = [band.start as u32, band.end as u32];
            }
        }
        self.logical.write(queue, &self.mask);

        let local = Rect { x: 0, y: 0, ..rect };
        self.layer.clear();
        self.layer.resize(rect.width * rect.height, 0);
        if let Some((world, (_, time))) = scene {
            if let Some(rain) = world.precipitation {
                rain.draw_layer(
                    &mut self.layer,
                    rect.width,
                    view_height,
                    *time,
                    Some((&self.mask, rows)),
                );
            }
            crate::modern3d::draw_hud(&world.hud, &mut self.layer, rect.width, local, true);
        }
        modern.finish_text(&mut self.layer, rect.width, local, true);
        let mut overlay_width = rect.width;
        let mut overlay_rect = local;
        if let Some((panel, dashboard)) = dashboard {
            let window_width = frame.texture.width() as usize;
            if panel.uses_glass() && rect.width < window_width {
                overlay_width = window_width;
                overlay_rect.x = rect.x;
                self.layer.resize(overlay_width * rect.height, 0);
                // Move the already-drawn HUD into the wider layer without changing its origin.
                for y in (0..rect.height).rev() {
                    let from = y * rect.width;
                    let to = y * overlay_width + rect.x;
                    self.layer.copy_within(from..from + rect.width, to);
                    self.layer[y * overlay_width..to].fill(0);
                    self.layer[to + rect.width..(y + 1) * overlay_width].fill(0);
                }
            }
            panel.draw_panel(
                &mut self.layer,
                overlay_width,
                overlay_rect,
                dashboard,
                modern,
                true,
            );
        }
        if (self.overlay.texture.width(), self.overlay.texture.height())
            != (overlay_width as u32, rect.height as u32)
        {
            self.overlay = Image::new(device, [overlay_width, rect.height], UPLOAD);
        }
        self.overlay.write(queue, &self.layer);

        let parameters = [
            rect.x as u32,
            rect.y as u32,
            rect.width as u32,
            rect.height as u32,
            view_height as u32,
            rows as u32,
            bands[0][0],
            bands[0][1],
            bands[1][0],
            bands[1][1],
            u32::from(self.config.format.is_srgb()),
            u32::from(scene.is_some_and(|(world, _)| world.ship_preview))
                | (u32::from(banner.is_some()) << 1),
        ];
        queue.write_buffer(&self.parameters, 0, bytemuck::cast_slice(&parameters));
        let art = |index: usize| {
            self.art[index]
                .as_ref()
                .map_or(&self.empty.view, |(_, image)| &image.view)
        };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Modern presentation layers"),
            layout: &self.compose.get_bind_group_layout(0),
            entries: &[
                binding(0, &self.logical.view),
                binding(1, &self.scaled[1].view),
                binding(2, scene.map_or(&self.empty.view, |(_, (view, _))| view)),
                binding(3, &self.overlay.view),
                binding(4, art(0)),
                binding(5, art(1)),
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: self.parameters.as_entire_binding(),
                },
                binding(8, banner.unwrap_or(&self.empty.view)),
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        for (target, source) in self.scaled.iter().zip(&self.scale_groups) {
            draw(&mut encoder, &target.view, &self.upscale, source, None);
        }
        let target = frame.texture.create_view(&Default::default());
        let viewport = Rect {
            x: if overlay_width > rect.width {
                0
            } else {
                rect.x
            },
            width: overlay_width,
            ..rect
        };
        draw(&mut encoder, &target, &self.compose, &group, Some(viewport));
        if let Some(video) = video {
            let format = self.config.format;
            let view_rows = if dashboard.is_some_and(|(_, dash)| dash.glass.is_some()) {
                crate::glass_dash::forward_view_rows(rect)
            } else {
                rect.height
            };
            self.hologram
                .get_or_insert_with(|| HologramPass::new(device, format))
                .draw(
                    device,
                    queue,
                    &mut encoder,
                    &target,
                    (rect, view_rows),
                    video,
                );
        }
        queue.submit([encoder.finish()]);
        queue.present(frame);
    }

    /// Show `picture`, opaque and the size of the window, as it is: the loading
    /// screen, drawn before there is any scene to compose.
    pub(crate) fn draw_picture(
        &mut self,
        renderer: &Renderer,
        frame: wgpu::SurfaceTexture,
        picture: &[u32],
    ) {
        let device = renderer.device();
        let queue = renderer.queue();
        let size = [self.config.width, self.config.height];
        // `acquire` zeroes the width to force a reconfigure; the picture's own
        // frame says how big it is.
        let size = if size[0] == 0 {
            [frame.texture.width(), frame.texture.height()]
        } else {
            size
        };
        if (self.overlay.texture.width(), self.overlay.texture.height()) != (size[0], size[1]) {
            self.overlay = Image::new(device, [size[0] as usize, size[1] as usize], UPLOAD);
        }
        self.overlay.write(queue, picture);
        let mut parameters = [0u32; 12];
        parameters[2..4].copy_from_slice(&size);
        parameters[10] = u32::from(self.config.format.is_srgb());
        queue.write_buffer(&self.parameters, 0, bytemuck::cast_slice(&parameters));
        // The picture covers everything, so the other layers are never read.
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Modern loading screen"),
            layout: &self.compose.get_bind_group_layout(0),
            entries: &[
                binding(0, &self.logical.view),
                binding(1, &self.scaled[1].view),
                binding(2, &self.empty.view),
                binding(3, &self.overlay.view),
                binding(4, &self.empty.view),
                binding(5, &self.empty.view),
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: self.parameters.as_entire_binding(),
                },
                binding(8, &self.empty.view),
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        let target = frame.texture.create_view(&Default::default());
        draw(&mut encoder, &target, &self.compose, &group, None);
        queue.submit([encoder.finish()]);
        queue.present(frame);
    }
}

fn binding(index: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding: index,
        resource: wgpu::BindingResource::TextureView(view),
    }
}

fn draw(
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    group: &wgpu::BindGroup,
    viewport: Option<Rect>,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Modern window composition"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    });
    if let Some(rect) = viewport {
        pass.set_viewport(
            rect.x as f32,
            rect.y as f32,
            rect.width as f32,
            rect.height as f32,
            0.0,
            1.0,
        );
    }
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, group, &[]);
    pass.draw(0..3, 0..1);
}
