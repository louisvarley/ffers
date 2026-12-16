//! The GPU pass that draws a [`Hologram`] over an already drawn frame.

use super::Hologram;
use crate::display::Rect;
use ffe_render::wgpu;

/// The uniform block of `hologram.wgsl`.
const UNIFORM_BYTES: u64 = 48;

/// The pipeline and picture for one target format.
pub struct HologramPass {
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    picture: Option<wgpu::Texture>,
    srgb: bool,
}

impl HologramPass {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Holographic video"),
            source: wgpu::ShaderSource::Wgsl(include_str!("hologram.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Holographic video"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("fullscreen"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("project"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            uniform: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Holographic video placement"),
                size: UNIFORM_BYTES,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            picture: None,
            srgb: format.is_srgb(),
        }
    }

    /// Draw `hologram` over `target`, whose game picture occupies `rect`.
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        viewport: (Rect, usize),
        hologram: &Hologram,
    ) {
        let (rect, view_rows) = viewport;
        let size = wgpu::Extent3d {
            width: hologram.width,
            height: hologram.height,
            depth_or_array_layers: 1,
        };
        if rect.width == 0
            || rect.height == 0
            || view_rows == 0
            || size.width == 0
            || size.height == 0
            || hologram.pixels.len() != (size.width * size.height * 4) as usize
        {
            return;
        }
        if self.picture.as_ref().is_none_or(|held| held.size() != size) {
            self.picture = Some(device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Holographic video picture"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            }));
        }
        let Some(picture) = &self.picture else {
            return;
        };
        queue.write_texture(
            picture.as_image_copy(),
            &hologram.pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.width * 4),
                rows_per_image: None,
            },
            size,
        );
        let floats = [
            rect.x as f32,
            rect.y as f32,
            rect.width as f32,
            rect.height as f32,
            crate::fmv::ORIGIN.0 as f32,
            crate::fmv::ORIGIN.1 as f32,
            hologram.seconds,
            hologram.remaining,
        ];
        let mut block = [0u32; (UNIFORM_BYTES / 4) as usize];
        for (word, value) in block.iter_mut().zip(floats) {
            *word = value.to_bits();
        }
        block[floats.len()] = u32::from(self.srgb);
        queue.write_buffer(&self.uniform, 0, bytemuck::cast_slice(&block));
        let view = picture.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Holographic video"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.uniform.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Holographic video"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_viewport(
            rect.x as f32,
            rect.y as f32,
            rect.width as f32,
            rect.height as f32,
            0.0,
            1.0,
        );
        pass.set_scissor_rect(
            rect.x as u32,
            rect.y as u32,
            rect.width as u32,
            view_rows.min(rect.height) as u32,
        );
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: (u32, u32) = (960, 600);

    /// A made-up caller (no game art): a head and shoulders on a transparent
    /// background, with some grain.
    fn caller(seconds: f64, remaining: f64) -> Hologram {
        let side = 120usize;
        let colours = [
            None,
            Some(0x00d8_a080),
            Some(0x00c8_9072),
            Some(0x0050_3224),
            Some(0x0038_5890),
            Some(0x00e8_e8e8),
            Some(0x0020_2030),
        ];
        let mut frame = vec![0u8; side * side];
        for y in 0..side {
            for x in 0..side {
                let (dx, dy) = (x as i32 - 60, y as i32 - 52);
                let head = dx * dx * 16 + dy * dy * 10 < 26 * 26 * 16;
                let hair = head && dy < -20;
                let body = y > 84 && (dx * dx) / 4 + (y as i32 - 128).pow(2) < 46 * 46;
                let eye = dy.abs() < 3 && (dx.abs() - 10).abs() < 4;
                let mouth = (dy - 17).abs() < 2 && dx.abs() < 9;
                frame[y * side + x] = if eye || mouth {
                    6
                } else if hair {
                    3
                } else if head {
                    1 + u8::from((x * 7 + y * 13) % 11 == 0)
                } else if body {
                    if dx.abs() < 3 {
                        5
                    } else {
                        4
                    }
                } else {
                    0
                };
            }
        }
        Hologram::new(&frame, &colours, (120, 120), seconds, remaining)
    }

    /// The pass over a plain page, read back as RGBA rows; `None` without a GPU.
    fn project(hologram: &Hologram, view_rows: u32) -> Option<(Vec<u8>, [u8; 4])> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .ok()?;
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let size = wgpu::Extent3d {
            width: PAGE.0,
            height: PAGE.1,
            depth_or_array_layers: 1,
        };
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let page = [20u8, 24, 34, 255];
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: f64::from(page[0]) / 255.0,
                        g: f64::from(page[1]) / 255.0,
                        b: f64::from(page[2]) / 255.0,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        let rect = Rect {
            x: 0,
            y: 0,
            width: PAGE.0 as usize,
            height: PAGE.1 as usize,
        };
        HologramPass::new(&device, format).draw(
            &device,
            &queue,
            &mut encoder,
            &view,
            (rect, view_rows as usize),
            hologram,
        );
        let row = PAGE.0 * 4;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * PAGE.1),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            size,
        );
        queue.submit([encoder.finish()]);
        buffer.map_async(wgpu::MapMode::Read, .., |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let pixels = buffer.get_mapped_range(..).ok()?.to_vec();
        Some((pixels, page))
    }

    /// The caller is projected where the video plays; its transparent
    /// background and the rest of the page keep showing, and nothing is left
    /// once the clip has ended. `FFE_HOLOGRAM_SHOT=DIR` writes the pictures.
    #[test]
    fn the_projection_covers_the_clips_place_only() {
        let Some((pixels, page)) = project(&caller(2.0, 3.0), PAGE.1) else {
            eprintln!("skipped: no graphics adapter");
            return;
        };
        // A 960x600 window is three window pixels to one page pixel.
        let at = |pixels: &[u8], x: usize, y: usize| -> [u8; 4] {
            let (x, y) = (x * 3 + 1, y * 3 + 1);
            pixels[(y * PAGE.0 as usize + x) * 4..][..4]
                .try_into()
                .unwrap()
        };
        let face = at(&pixels, 1 + 60, 17 + 60);
        assert_ne!(face, page, "the face is drawn");
        assert_eq!(
            at(&pixels, 1 + 3, 17 + 3),
            page,
            "transparency shows the page"
        );
        assert_eq!(
            at(&pixels, 200, 80),
            page,
            "the page beside it is untouched"
        );
        assert_eq!(at(&pixels, 60, 170), page, "nothing over the console");
        let (clipped, _) = project(&caller(2.0, 3.0), 70 * 3).unwrap();
        assert_eq!(at(&clipped, 60, 69), at(&pixels, 60, 69));
        assert_eq!(
            at(&clipped, 60, 70),
            page,
            "the scissor protects the console"
        );
        let (ending, _) = project(&caller(2.0, 0.12), PAGE.1).unwrap();
        let mut lost = 0;
        let mut intact = 0;
        for y in 66..80 {
            for x in 50..70 {
                let steady = at(&pixels, x, y);
                assert_ne!(steady, page, "sample lies on the caller's face");
                let during_shutdown = at(&ending, x, y);
                assert!(during_shutdown == page || during_shutdown == steady);
                lost += usize::from(during_shutdown == page);
                intact += usize::from(during_shutdown == steady);
            }
        }
        assert!(lost > 0 && intact > 0, "the signal breaks into strips");
        let (ended, _) = project(&caller(2.0, 0.0), PAGE.1).unwrap();
        assert_eq!(at(&ended, 1 + 60, 17 + 60), page, "switched off at the end");
        if let Some(dir) = std::env::var_os("FFE_HOLOGRAM_SHOT") {
            for (name, seconds, remaining) in [
                ("steady", 2.0, 3.0),
                ("starting", 0.2, 5.0),
                ("ending", 6.0, 0.12),
            ] {
                let (pixels, _) = project(&caller(seconds, remaining), PAGE.1).unwrap();
                let mut ppm = format!("P6\n{} {}\n255\n", PAGE.0, PAGE.1).into_bytes();
                for pixel in pixels.chunks_exact(4) {
                    ppm.extend_from_slice(&pixel[..3]);
                }
                std::fs::write(std::path::Path::new(&dir).join(format!("{name}.ppm")), ppm)
                    .unwrap();
            }
        }
    }
}
