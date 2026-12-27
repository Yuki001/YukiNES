//! The window and the offscreen AVI recorder use the same player compositor.
//! Each device caches its own text texture and streams the spectrum and playback time.

use super::overlay;
use super::readback::FrameGpu;
use super::shader_lib::{compile_wgsl_validated, read_shader};
use super::wgpu_renderer::frame_texture;
use yukines_desktop::nsf_screen::{
    bars, MeterLayout, NsfFrame, NsfPanel, CHANNELS, GRAPH, HEIGHT, SPECTRUM_BAR_COUNT, WIDTH,
};

const HEADER_BYTES: usize = 32;
// Spectrum, progress, two layout vectors and one RGB + level vector per channel.
const DYNAMIC_BYTES: usize = SPECTRUM_BAR_COUNT * 4 + (3 + CHANNELS.len()) * 16;

#[derive(Default)]
pub(super) struct NsfRenderer {
    pipeline: Option<wgpu::RenderPipeline>,
    layers: Option<Layers>,
}

struct Layers {
    scale: u32,
    panel: Option<NsfPanel>,
    text: wgpu::Texture,
    output: wgpu::Texture,
    view: wgpu::TextureView,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
}

impl Layers {
    fn new(gpu: &FrameGpu, scale: u32) -> Self {
        let size = (WIDTH as u32 * scale, HEIGHT as u32 * scale);
        let (text, text_view) = frame_texture(
            &gpu.device,
            "NSF text",
            size,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        let (output, view) = frame_texture(
            &gpu.device,
            "NSF player",
            size,
            wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC,
        );
        let uniform = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("NSF spectrum"),
            size: (HEADER_BYTES + DYNAMIC_BYTES) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = gpu.display_bind_group_for(&text_view, &uniform);
        let bars = bars();
        let mut header = [0u8; HEADER_BYTES];
        header[..4].copy_from_slice(&(bars.count as u32).to_le_bytes());
        for (slot, value) in header[4..].chunks_exact_mut(4).zip([
            bars.x0,
            bars.y_base,
            bars.pitch,
            bars.width,
            bars.max_height,
            WIDTH,
            HEIGHT,
        ]) {
            slot.copy_from_slice(&(value as f32).to_le_bytes());
        }
        gpu.queue.write_buffer(&uniform, 0, &header);
        Self {
            scale,
            panel: None,
            text,
            output,
            view,
            uniform,
            bind,
        }
    }
}

impl NsfRenderer {
    pub fn encode(
        &mut self,
        gpu: &FrameGpu,
        encoder: &mut wgpu::CommandEncoder,
        frame: &NsfFrame,
        scale: u32,
    ) -> Result<wgpu::Texture, String> {
        if self.pipeline.is_none() {
            let name = "nsf-screen.wgsl";
            let source = read_shader(&gpu.shaders_dir, name)?;
            let module = compile_wgsl_validated(&gpu.device, name, &source)?;
            self.pipeline = Some(FrameGpu::create_display_pipeline_checked(
                &gpu.device,
                &gpu.display_pl,
                &module,
                wgpu::TextureFormat::Rgba8Unorm,
                name,
            )?);
        }
        if self
            .layers
            .as_ref()
            .is_none_or(|layers| layers.scale != scale)
        {
            self.layers = Some(Layers::new(gpu, scale));
        }
        let layers = self.layers.as_mut().expect("NSF layers");
        if layers.panel.as_ref() != Some(&frame.panel) {
            let rgba = overlay::nsf(&frame.panel, scale as i32)?;
            gpu.queue.write_texture(
                layers.text.as_image_copy(),
                &rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(layers.text.width() * 4),
                    rows_per_image: None,
                },
                layers.text.size(),
            );
            layers.panel = Some(frame.panel.clone());
        }

        let meters = MeterLayout::new(frame.panel.state.expansion_flags);
        let params = [
            frame.playback_fraction().unwrap_or(-1.0),
            (GRAPH.1 + GRAPH.3 + 3) as f32,
            2.0,
            0.0,
            MeterLayout::RIGHT as f32,
            MeterLayout::TOP as f32,
            MeterLayout::HEIGHT as f32,
            MeterLayout::ROWS as f32,
            (meters.width + MeterLayout::GAP) as f32,
            meters.width as f32,
            meters.step as f32,
            meters.channels().count() as f32,
        ];
        let channels = meters.channels().flat_map(|i| {
            let [r, g, b] = CHANNELS[i].1;
            [r, g, b, frame.channel_levels[i]].map(f32::from)
        });
        let mut levels = [0u8; DYNAMIC_BYTES];
        for (slot, value) in levels
            .chunks_exact_mut(4)
            .zip(frame.spectrum.iter().copied().chain(params).chain(channels))
        {
            slot.copy_from_slice(&value.to_le_bytes());
        }
        gpu.queue
            .write_buffer(&layers.uniform, HEADER_BYTES as u64, &levels);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("NSF player"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &layers.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(self.pipeline.as_ref().expect("NSF pipeline"));
        pass.set_bind_group(0, &layers.bind, &[]);
        pass.draw(0..3, 0..1);
        Ok(layers.output.clone())
    }
}
