//! A live picture for screens that stand inside a scene: a small scene of its own is drawn,
//! a layer of straight-alpha art is laid over it, and faces marked
//! [`crate::FaceTexture::screen`] show the result.

use crate::{BackgroundTexture, Scene, Targets, COLOUR_FORMAT};

/// The picture's size. A scene and its overlay for [`crate::Renderer::render_screen`] are
/// this large.
pub const SCREEN_SIZE: [u32; 2] = [1024, 512];
/// How many pictures there are, held one above another in one texture: picture `n` is the
/// band of texture height from `n / SCREENS` to `(n + 1) / SCREENS`.
pub const SCREENS: usize = 2;
/// Mip levels, so a distant screen does not shimmer.
const LEVELS: u32 = 7;

const SHADER: &str = r#"
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var smoothing: sampler;
struct Out { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) k: u32) -> Out {
    let uv = vec2<f32>(f32((k << 1u) & 2u), f32(k & 2u));
    return Out(vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0), uv);
}
@fragment fn fs(i: Out) -> @location(0) vec4<f32> {
    return textureSampleLevel(source, smoothing, i.uv, 0.0);
}
"#;

pub(crate) struct Screens {
    /// Every level, as the scene samples it.
    view: wgpu::TextureView,
    levels: Vec<wgpu::TextureView>,
    overlay: wgpu::Texture,
    copy: wgpu::RenderPipeline,
    blend: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// The small scene's own targets and background, kept apart from the main scene's.
    pub(crate) targets: Option<Targets>,
    pub(crate) background: Option<BackgroundTexture>,
}

impl Screens {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let [width, height] = SCREEN_SIZE;
        let texture = |levels, format, usage, tall| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("screen picture"),
                size: wgpu::Extent3d {
                    width,
                    height: tall,
                    depth_or_array_layers: 1,
                },
                mip_level_count: levels,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let picture = texture(
            LEVELS,
            COLOUR_FORMAT,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            height * SCREENS as u32,
        );
        let overlay = texture(
            1,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            height,
        );
        let levels = (0..LEVELS)
            .map(|level| {
                picture.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("screen layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("screen shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("screen pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let pipeline = |blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("screen pipeline"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOUR_FORMAT,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let copy = pipeline(None);
        let blend = pipeline(Some(wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        }));
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("screen sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            view: picture.create_view(&Default::default()),
            levels,
            overlay,
            copy,
            blend,
            layout,
            sampler,
            targets: None,
            background: None,
        }
    }

    pub(crate) fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    /// Put `scene` (a finished picture) into screen `index`, lay `art` over it and refill
    /// the smaller levels.
    pub(crate) fn compose(
        &self,
        index: usize,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &wgpu::TextureView,
        art: Option<&[u8]>,
    ) {
        let [width, height] = SCREEN_SIZE;
        let art = art.filter(|art| art.len() == (width * height * 4) as usize);
        if let Some(art) = art {
            queue.write_texture(
                self.overlay.as_image_copy(),
                art,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(height),
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
        }
        let overlay = self.overlay.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut draw = |source: &wgpu::TextureView,
                        target: &wgpu::TextureView,
                        pipeline: &wgpu::RenderPipeline,
                        band: Option<usize>| {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("screen bindings"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(source),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("screen pass"),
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
            if let Some(band) = band {
                let top = (band as u32 * height) as f32;
                pass.set_viewport(0.0, top, width as f32, height as f32, 0.0, 1.0);
            }
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        };
        let band = Some(index.min(SCREENS - 1));
        draw(scene, &self.levels[0], &self.copy, band);
        if art.is_some() {
            draw(&overlay, &self.levels[0], &self.blend, band);
        }
        for pair in self.levels.windows(2) {
            draw(&pair[0], &pair[1], &self.copy, None);
        }
        queue.submit([encoder.finish()]);
    }
}

impl crate::Renderer {
    /// Draw `scene`, of [`SCREEN_SIZE`], with `art` (straight-alpha RGBA of the same size)
    /// over it, into picture `index`, which screen faces show from now on.
    pub fn render_screen(&mut self, index: usize, scene: &Scene, art: Option<&[u8]>) {
        let targets = std::mem::replace(&mut self.targets, self.screens.targets.take());
        let background =
            std::mem::replace(&mut self.background_texture, self.screens.background.take());
        // The picture is graded once, with the scene that shows it.
        let grade = std::mem::take(&mut self.grade);
        let view = self.render_texture_inner(scene, false, false);
        self.grade = grade;
        self.screens.targets = std::mem::replace(&mut self.targets, targets);
        self.screens.background = std::mem::replace(&mut self.background_texture, background);
        self.screens
            .compose(index, &self.device, &self.queue, &view, art);
    }
}
