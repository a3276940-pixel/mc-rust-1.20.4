//! wgpu renderer. For now: the GUI (textured, tinted quads in GUI pixels) and the title-screen
//! panorama cube. The world renderer joins this crate in step 3.
//!
//! Colors are treated like vanilla does: 8-bit values blended without sRGB conversion, so the
//! renderer prefers non-sRGB surface formats.

mod gui;
mod panorama;

pub use gui::{DrawList, TextureId, Vertex};
pub use panorama::Panorama;

use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

/// Device, queue and output format shared by the renderers.
pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

/// Minimal executor for wgpu's futures, which resolve promptly on native backends.
pub fn block_on<F: Future>(f: F) -> F::Output {
    fn waker() -> Waker {
        fn clone(p: *const ()) -> RawWaker {
            RawWaker::new(p, &VTABLE)
        }
        fn noop(_: *const ()) {}
        static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
        // SAFETY: the vtable functions ignore the data pointer.
        unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) }
    }
    let waker = waker();
    let mut cx = Context::from_waker(&waker);
    let mut f = std::pin::pin!(f);
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::yield_now();
    }
}

impl Gpu {
    /// Create a device. `surface` lets the adapter be chosen for presentation compatibility.
    pub fn new(instance: wgpu::Instance, surface: Option<&wgpu::Surface<'_>>) -> Result<Gpu, String> {
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface,
            force_fallback_adapter: false,
        }))
        .ok_or("no suitable GPU adapter")?;
        let (device, queue) = block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("mc-rs"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        ))
        .map_err(|e| format!("request_device: {e}"))?;
        Ok(Gpu { instance, adapter, device, queue })
    }

    pub fn default_instance() -> wgpu::Instance {
        wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::PRIMARY, ..Default::default() })
    }

    pub fn adapter_name(&self) -> String {
        let i = self.adapter.get_info();
        format!("{} ({:?})", i.name, i.backend)
    }
}

/// Pick a non-sRGB format if the surface offers one (vanilla blends in gamma space).
pub fn pick_format(caps: &wgpu::SurfaceCapabilities) -> wgpu::TextureFormat {
    caps.formats.iter().copied().find(|f| !f.is_srgb()).unwrap_or(caps.formats[0])
}

/// GUI + panorama renderer for one output format.
pub struct Renderer {
    pub gpu: Arc<Gpu>,
    pub format: wgpu::TextureFormat,
    gui: gui::GuiPipeline,
    panorama: panorama::PanoramaPipeline,
}

impl Renderer {
    pub fn new(gpu: Arc<Gpu>, format: wgpu::TextureFormat) -> Renderer {
        let gui = gui::GuiPipeline::new(&gpu.device, format);
        let panorama = panorama::PanoramaPipeline::new(&gpu.device, format);
        Renderer { gpu, format, gui, panorama }
    }

    /// Upload an RGBA8 image; returns a handle for draw lists.
    pub fn upload(&mut self, width: u32, height: u32, rgba: &[u8]) -> TextureId {
        self.gui.upload(&self.gpu.device, &self.gpu.queue, width, height, rgba)
    }

    pub fn texture_size(&self, id: TextureId) -> (u32, u32) {
        self.gui.size(id)
    }

    /// Load the six panorama faces (0 front, 1 right, 2 back, 3 left, 4 top, 5 bottom).
    pub fn set_panorama(&mut self, faces: [(u32, u32, &[u8]); 6]) {
        self.panorama.set_faces(&self.gpu.device, &self.gpu.queue, faces);
    }

    pub fn has_panorama(&self) -> bool {
        self.panorama.ready()
    }

    /// Draw one frame into `target` (physical size `w` x `h`).
    pub fn render(&mut self, list: &DrawList, target: &wgpu::TextureView, w: u32, h: u32) {
        let device = &self.gpu.device;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame") });
        if let Some(p) = &list.panorama {
            self.panorama.prepare(&self.gpu.queue, p, w as f32 / h.max(1) as f32);
        }
        self.gui.prepare(device, &self.gpu.queue, list);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: list.clear[0] as f64,
                            g: list.clear[1] as f64,
                            b: list.clear[2] as f64,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            if list.panorama.is_some() {
                self.panorama.draw(&mut pass);
            }
            self.gui.draw(&mut pass, list);
        }
        self.gpu.queue.submit([encoder.finish()]);
    }

    /// Render offscreen and read the pixels back as RGBA8 (for screenshots and tests).
    pub fn render_to_rgba(&mut self, list: &DrawList, w: u32, h: u32) -> Vec<u8> {
        let device = &self.gpu.device;
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        self.render(list, &view, w, h);
        let row = (w * 4).div_ceil(256) * 256;
        let buf = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (row * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::ImageCopyTexture { texture: &tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::ImageCopyBuffer {
                buffer: &buf,
                layout: wgpu::ImageDataLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        self.gpu.queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.expect("map readback buffer"));
        self.gpu.device.poll(wgpu::Maintain::Wait);
        let data = slice.get_mapped_range();
        let bgra = matches!(self.format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let r = &data[(y * row) as usize..(y * row + w * 4) as usize];
            for px in r.chunks_exact(4) {
                if bgra {
                    out.extend([px[2], px[1], px[0], 255]);
                } else {
                    out.extend([px[0], px[1], px[2], 255]);
                }
            }
        }
        out
    }
}
