//! GUI quads: one pipeline, one bind group per texture, draws batched by texture.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextureId(pub usize);

/// Position in GUI pixels, texture coordinates (0..1, repeat), RGBA tint.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Vertex {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub color: [u8; 4],
}

/// One panorama frame: camera angles in degrees and overall alpha.
#[derive(Clone, Copy, Debug)]
pub struct PanoramaDraw {
    pub pitch: f32,
    pub yaw: f32,
}

/// Everything a screen wants drawn this frame, independent of wgpu.
pub struct DrawList {
    /// GUI pixels per physical pixel is 1/scale; the GUI is `gui_w` x `gui_h` units.
    pub gui_w: f32,
    pub gui_h: f32,
    pub clear: [f32; 3],
    pub panorama: Option<PanoramaDraw>,
    /// Camera for the world pass; `None` on menu screens.
    pub world: Option<crate::world::WorldFrame>,
    pub verts: Vec<Vertex>,
    /// Draw ranges: texture, vertices, and whether they multiply the screen instead of
    /// blending over it.
    pub batches: Vec<(TextureId, Range<u32>, bool)>,
}

impl DrawList {
    pub fn new(gui_w: f32, gui_h: f32) -> DrawList {
        DrawList {
            gui_w,
            gui_h,
            clear: [0.0; 3],
            panorama: None,
            world: None,
            verts: Vec::new(),
            batches: Vec::new(),
        }
    }

    /// Append a quad given its four corners (top-left, top-right, bottom-right, bottom-left).
    pub fn quad(
        &mut self,
        tex: TextureId,
        corners: [[f32; 2]; 4],
        uvs: [[f32; 2]; 4],
        color: [u8; 4],
    ) {
        self.quad4(tex, corners, uvs, [color; 4]);
    }

    /// Like `quad` with a color per corner (for gradients).
    pub fn quad4(
        &mut self,
        tex: TextureId,
        corners: [[f32; 2]; 4],
        uvs: [[f32; 2]; 4],
        colors: [[u8; 4]; 4],
    ) {
        self.push_quad(tex, corners, uvs, colors, false);
    }

    /// A quad that darkens what is under it by its colour, `blendFuncSeparate(ZERO,
    /// ONE_MINUS_SRC_COLOR, ONE, ZERO)` (the vignette).
    pub fn quad_multiply(
        &mut self,
        tex: TextureId,
        corners: [[f32; 2]; 4],
        uvs: [[f32; 2]; 4],
        color: [u8; 4],
    ) {
        self.push_quad(tex, corners, uvs, [color; 4], true);
    }

    fn push_quad(
        &mut self,
        tex: TextureId,
        corners: [[f32; 2]; 4],
        uvs: [[f32; 2]; 4],
        colors: [[u8; 4]; 4],
        multiply: bool,
    ) {
        let start = self.verts.len() as u32;
        for i in [0, 1, 2, 0, 2, 3] {
            self.verts.push(Vertex {
                pos: corners[i],
                uv: uvs[i],
                color: colors[i],
            });
        }
        match self.batches.last_mut() {
            Some((t, r, m)) if *t == tex && r.end == start && *m == multiply => r.end += 6,
            _ => self.batches.push((tex, start..start + 6, multiply)),
        }
    }

    /// Axis-aligned textured rectangle.
    #[allow(clippy::too_many_arguments)]
    pub fn rect(
        &mut self,
        tex: TextureId,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        uv0: [f32; 2],
        uv1: [f32; 2],
        color: [u8; 4],
    ) {
        self.quad(
            tex,
            [[x, y], [x + w, y], [x + w, y + h], [x, y + h]],
            [
                [uv0[0], uv0[1]],
                [uv1[0], uv0[1]],
                [uv1[0], uv1[1]],
                [uv0[0], uv1[1]],
            ],
            color,
        );
    }

    pub fn set_panorama(&mut self, pitch: f32, yaw: f32) {
        self.panorama = Some(PanoramaDraw { pitch, yaw });
    }
}

struct Texture {
    bind_group: wgpu::BindGroup,
    size: (u32, u32),
    _tex: wgpu::Texture,
}

pub(crate) struct GuiPipeline {
    pipeline: wgpu::RenderPipeline,
    /// For quads that darken the screen by their colour.
    multiply: wgpu::RenderPipeline,
    tex_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    uniform_group: wgpu::BindGroup,
    vbuf: wgpu::Buffer,
    vcap: u64,
    textures: Vec<Texture>,
}

const SHADER: &str = r#"
struct U { scale: vec2<f32>, _pad: vec2<f32> };
@group(0) @binding(0) var<uniform> u: U;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VO {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs(@location(0) p: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) c: vec4<f32>) -> VO {
    var o: VO;
    o.pos = vec4<f32>(p.x * u.scale.x - 1.0, 1.0 - p.y * u.scale.y, 0.0, 1.0);
    o.uv = uv;
    o.color = c;
    return o;
}

@fragment
fn fs(i: VO) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, i.uv) * i.color;
    if (c.a < 0.004) {
        discard;
    }
    return c;
}
"#;

impl GuiPipeline {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> GuiPipeline {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gui"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gui uniform"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let tex_layout = texture_layout(device);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gui"),
            bind_group_layouts: &[&uniform_layout, &tex_layout],
            push_constant_ranges: &[],
        });
        let make = |blend: wgpu::BlendState| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("gui"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4],
                }],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        })
        };
        let pipeline = make(wgpu::BlendState::ALPHA_BLENDING);
        let multiply = make(wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::OneMinusSrc,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::Zero,
                operation: wgpu::BlendOperation::Add,
            },
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gui uniform"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gui uniform"),
            layout: &uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let vcap = 64 * 1024;
        let vbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gui vertices"),
            size: vcap,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        GuiPipeline {
            pipeline,
            multiply,
            tex_layout,
            sampler: nearest_sampler(device, wgpu::AddressMode::Repeat),
            uniform,
            uniform_group,
            vbuf,
            vcap,
            textures: Vec::new(),
        }
    }

    pub fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        w: u32,
        h: u32,
        rgba: &[u8],
    ) -> TextureId {
        let tex = create_texture(device, queue, w, h, rgba);
        let view = tex.create_view(&Default::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gui texture"),
            layout: &self.tex_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        self.textures.push(Texture {
            bind_group,
            size: (w, h),
            _tex: tex,
        });
        TextureId(self.textures.len() - 1)
    }

    pub fn size(&self, id: TextureId) -> (u32, u32) {
        self.textures[id.0].size
    }

    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, list: &DrawList) {
        let scale = [2.0 / list.gui_w, 2.0 / list.gui_h, 0.0, 0.0];
        queue.write_buffer(&self.uniform, 0, &f32s_to_bytes(&scale));
        let bytes = vertex_bytes(&list.verts);
        if bytes.len() as u64 > self.vcap {
            self.vcap = (bytes.len() as u64).next_power_of_two();
            self.vbuf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gui vertices"),
                size: self.vcap,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !bytes.is_empty() {
            queue.write_buffer(&self.vbuf, 0, &bytes);
        }
    }

    pub fn draw<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>, list: &DrawList) {
        if list.verts.is_empty() {
            return;
        }
        pass.set_bind_group(0, &self.uniform_group, &[]);
        pass.set_vertex_buffer(0, self.vbuf.slice(..));
        for (tex, range, multiply) in &list.batches {
            if let Some(t) = self.textures.get(tex.0) {
                pass.set_pipeline(if *multiply {
                    &self.multiply
                } else {
                    &self.pipeline
                });
                pass.set_bind_group(1, &t.bind_group, &[]);
                pass.draw(range.clone(), 0..1);
            }
        }
    }
}

pub(crate) fn texture_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("texture"),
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
    })
}

pub(crate) fn nearest_sampler(device: &wgpu::Device, mode: wgpu::AddressMode) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("nearest"),
        address_mode_u: mode,
        address_mode_v: mode,
        address_mode_w: mode,
        mag_filter: wgpu::FilterMode::Nearest,
        min_filter: wgpu::FilterMode::Nearest,
        mipmap_filter: wgpu::FilterMode::Nearest,
        ..Default::default()
    })
}

pub(crate) fn create_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    w: u32,
    h: u32,
    rgba: &[u8],
) -> wgpu::Texture {
    let size = wgpu::Extent3d {
        width: w,
        height: h,
        depth_or_array_layers: 1,
    };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("texture"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::ImageCopyTexture {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::ImageDataLayout {
            offset: 0,
            bytes_per_row: Some(4 * w),
            rows_per_image: Some(h),
        },
        size,
    );
    tex
}

pub(crate) fn f32s_to_bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_ne_bytes()).collect()
}

fn vertex_bytes(v: &[Vertex]) -> Vec<u8> {
    let mut out = Vec::with_capacity(std::mem::size_of_val(v));
    for x in v {
        out.extend(x.pos[0].to_ne_bytes());
        out.extend(x.pos[1].to_ne_bytes());
        out.extend(x.uv[0].to_ne_bytes());
        out.extend(x.uv[1].to_ne_bytes());
        out.extend(x.color);
    }
    out
}
