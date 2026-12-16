//! GPU time by stage, for `FFE_PROFILE_MODERN`. A timestamp is written between the stages of
//! a frame's command buffer; the gaps are each stage's GPU time. Needs the adapter's
//! `TIMESTAMP_QUERY` and `TIMESTAMP_QUERY_INSIDE_ENCODERS`; without them there is no timer and
//! nothing changes.

const SLOTS: u32 = 128;

pub(crate) struct GpuTimer {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
    labels: Vec<String>,
}

impl GpuTimer {
    /// The features the device must ask for, when the GPU profile is wanted (`FFE_PROFILE_GPU`:
    /// it waits for the GPU every frame, so it is kept apart from `FFE_PROFILE_MODERN`'s
    /// timings of the CPU) and the adapter has them.
    pub(crate) fn features(adapter: &wgpu::Adapter) -> wgpu::Features {
        let wanted =
            wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        if std::env::var_os("FFE_PROFILE_GPU").is_some() && adapter.features().contains(wanted) {
            wanted
        } else {
            wgpu::Features::empty()
        }
    }

    pub(crate) fn new(device: &wgpu::Device) -> Option<Self> {
        let wanted =
            wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        if !device.features().contains(wanted) {
            return None;
        }
        let bytes = SLOTS as u64 * 8;
        Some(Self {
            set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("gpu timer"),
                ty: wgpu::QueryType::Timestamp,
                count: SLOTS,
            }),
            resolve: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gpu timer resolve"),
                size: bytes,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            readback: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gpu timer readback"),
                size: bytes,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            labels: Vec::new(),
        })
    }

    /// Forget the last frame's stamps.
    pub(crate) fn begin(&mut self, encoder: &mut wgpu::CommandEncoder) {
        self.labels.clear();
        self.stamp(encoder, "start");
    }

    /// The end of the stage `label`.
    pub(crate) fn stamp(&mut self, encoder: &mut wgpu::CommandEncoder, label: impl Into<String>) {
        if (self.labels.len() as u32) < SLOTS {
            encoder.write_timestamp(&self.set, self.labels.len() as u32);
            self.labels.push(label.into());
        }
    }

    /// Queue the copy of this frame's stamps to the readback buffer.
    pub(crate) fn resolve(&mut self, encoder: &mut wgpu::CommandEncoder) {
        let count = self.labels.len() as u32;
        if count > 1 {
            encoder.resolve_query_set(&self.set, 0..count, &self.resolve, 0);
            encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.readback, 0, count as u64 * 8);
        }
    }

    /// After submit: wait for the frame and print each stage's time. Blocks, so only under the
    /// profile.
    pub(crate) fn report(&self, device: &wgpu::Device, period_ns: f32) {
        let count = self.labels.len();
        if count < 2 {
            return;
        }
        let slice = self.readback.slice(..count as u64 * 8);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let stamps: Vec<u64> = match slice.get_mapped_range() {
            Ok(data) => bytemuck::cast_slice::<u8, u64>(&data).to_vec(),
            Err(_) => return,
        };
        self.readback.unmap();
        let ms = |a: u64, b: u64| b.saturating_sub(a) as f64 * period_ns as f64 / 1.0e6;
        let mut line = format!(
            "MODERN gpu total {:.2} ms",
            ms(stamps[0], stamps[count - 1])
        );
        let mut sums: Vec<(String, f64)> = Vec::new();
        for i in 1..count {
            let time = ms(stamps[i - 1], stamps[i]);
            match sums.iter_mut().find(|(label, _)| *label == self.labels[i]) {
                Some((_, total)) => *total += time,
                None => sums.push((self.labels[i].clone(), time)),
            }
        }
        for (label, total) in sums {
            line += &format!(" | {label} {total:.2}");
        }
        eprintln!("{line}");
    }
}
