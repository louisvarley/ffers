//! A small asynchronous exposure measurement for direct window presentation.

use wgpu::BufferUsages as Usage;

const SHADER: &str = r#"
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> result: vec2<f32>;
var<workgroup> partial: array<vec2<f32>, 64>;

@compute @workgroup_size(64)
fn meter(@builtin(local_invocation_index) lane: u32) {
    let size = textureDimensions(image);
    var sum = vec2<f32>(0.0);
    // Sample at the centres of a 64 by 36 grid, keeping shadow and space out of the mean.
    for (var y = 0u; y < 36u; y++) {
        let at = (vec2<u32>(lane, y) * 2u + 1u) * size / vec2<u32>(128u, 72u);
        let rgb = textureLoad(image, vec2<i32>(at), 0).rgb;
        let luma = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        if luma > 0.03 {
            sum += vec2<f32>(log(luma), 1.0);
        }
    }
    partial[lane] = sum;
    workgroupBarrier();
    for (var step = 32u; step > 0u; step /= 2u) {
        if lane < step {
            partial[lane] += partial[lane + step];
        }
        workgroupBarrier();
    }
    if lane == 0u {
        result = partial[0];
    }
}
"#;

pub(crate) struct Meter {
    pipeline: wgpu::ComputePipeline,
    sum: wgpu::Buffer,
    readback: wgpu::Buffer,
    pending: Option<std::sync::mpsc::Receiver<bool>>,
}

impl Meter {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Modern exposure meter"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Modern exposure meter"),
            layout: None,
            module: &shader,
            entry_point: Some("meter"),
            compilation_options: Default::default(),
            cache: None,
        });
        let buffer = |label, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: 8,
                usage,
                mapped_at_creation: false,
            })
        };
        Self {
            pipeline,
            sum: buffer("Exposure sum", Usage::STORAGE | Usage::COPY_SRC),
            readback: buffer("Exposure readback", Usage::MAP_READ | Usage::COPY_DST),
            pending: None,
        }
    }

    pub(crate) fn measure(&mut self, device: &wgpu::Device) -> Option<Option<(f32, f32)>> {
        let pending = self.pending.as_ref()?;
        let _ = device.poll(wgpu::PollType::Poll);
        match pending.try_recv() {
            Ok(true) => {
                self.pending = None;
                let measured = self
                    .readback
                    .slice(..)
                    .get_mapped_range()
                    .ok()
                    .and_then(|bytes| {
                        let logs = f32::from_le_bytes(bytes[..4].try_into().unwrap());
                        let lit = f32::from_le_bytes(bytes[4..8].try_into().unwrap());
                        (lit > 0.0).then(|| ((logs / lit).exp(), lit / (64.0 * 36.0)))
                    });
                self.readback.unmap();
                Some(measured)
            }
            Ok(false) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.pending = None;
                None
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
        }
    }

    pub(crate) fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        image: &wgpu::TextureView,
    ) -> bool {
        if self.pending.is_some() {
            return false;
        }
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Exposure meter source"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(image),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.sum.as_entire_binding(),
                },
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&self.sum, 0, &self.readback, 0, 8);
        true
    }

    pub(crate) fn map(&mut self) {
        let (sender, receiver) = std::sync::mpsc::channel();
        self.readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = sender.send(result.is_ok());
            });
        self.pending = Some(receiver);
    }
}
