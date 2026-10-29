//! Title-screen panorama: six images on the inside of a cube seen from its center,
//! slowly rotating, like vanilla's `CubeMap` (85° vertical field of view).

use crate::gui::{create_texture, f32s_to_bytes, nearest_sampler, texture_layout, PanoramaDraw};

/// Public alias so callers can name the draw parameters.
pub type Panorama = PanoramaDraw;

pub(crate) struct PanoramaPipeline {
    pipeline: wgpu::RenderPipeline,
    tex_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    uniform_group: wgpu::BindGroup,
    vbuf: wgpu::Buffer,
    faces: Vec<wgpu::BindGroup>,
    _textures: Vec<wgpu::Texture>,
}

const SHADER: &str = r#"
struct U { mvp: mat4x4<f32> };
@group(0) @binding(0) var<uniform> u: U;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VO { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };

@vertex
fn vs(@location(0) p: vec3<f32>, @location(1) uv: vec2<f32>) -> VO {
    var o: VO;
    o.pos = u.mvp * vec4<f32>(p, 1.0);
    o.uv = uv;
    return o;
}

@fragment
fn fs(i: VO) -> @location(0) vec4<f32> {
    return textureSample(tex, samp, i.uv);
}
"#;

/// Cube faces as (center direction, right, up) in camera space: 0 front (-Z), 1 right (+X),
/// 2 back (+Z), 3 left (-X), 4 top (+Y), 5 bottom (-Y). Seen from inside.
const FACES: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
    ([0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
    ([0.0, 0.0, 1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    ([-1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
    ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
    ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
];

fn cube_vertices() -> Vec<u8> {
    let mut out = Vec::new();
    for (c, r, u) in FACES {
        let corner = |sx: f32, sy: f32| {
            [
                c[0] + r[0] * sx + u[0] * sy,
                c[1] + r[1] * sx + u[1] * sy,
                c[2] + r[2] * sx + u[2] * sy,
            ]
        };
        let quad = [
            (corner(-1.0, 1.0), [0.0, 0.0]),
            (corner(1.0, 1.0), [1.0, 0.0]),
            (corner(1.0, -1.0), [1.0, 1.0]),
            (corner(-1.0, -1.0), [0.0, 1.0]),
        ];
        for i in [0, 1, 2, 0, 2, 3] {
            let (p, uv) = quad[i];
            out.extend(f32s_to_bytes(&[p[0], p[1], p[2], uv[0], uv[1]]));
        }
    }
    out
}

type Mat = [[f32; 4]; 4];

fn mul(a: &Mat, b: &Mat) -> Mat {
    let mut o = [[0.0; 4]; 4];
    for (c, col) in o.iter_mut().enumerate() {
        for (r, v) in col.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[k][r] * b[c][k]).sum();
        }
    }
    o
}

fn perspective(fovy_deg: f32, aspect: f32, near: f32, far: f32) -> Mat {
    let f = 1.0 / (fovy_deg.to_radians() / 2.0).tan();
    // Column-major, depth mapped to 0..1.
    [
        [f / aspect, 0.0, 0.0, 0.0],
        [0.0, f, 0.0, 0.0],
        [0.0, 0.0, far / (near - far), -1.0],
        [0.0, 0.0, near * far / (near - far), 0.0],
    ]
}

fn rot_x(deg: f32) -> Mat {
    let (s, c) = deg.to_radians().sin_cos();
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, c, s, 0.0],
        [0.0, -s, c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn rot_y(deg: f32) -> Mat {
    let (s, c) = deg.to_radians().sin_cos();
    [
        [c, 0.0, -s, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [s, 0.0, c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

impl PanoramaPipeline {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("panorama"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("panorama uniform"),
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
            label: Some("panorama"),
            bind_group_layouts: &[&uniform_layout, &tex_layout],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("panorama"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: 20,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2],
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
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("panorama uniform"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("panorama uniform"),
            layout: &uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let verts = cube_vertices();
        let vbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("panorama cube"),
            size: verts.len() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: true,
        });
        vbuf.slice(..)
            .get_mapped_range_mut()
            .copy_from_slice(&verts);
        vbuf.unmap();
        PanoramaPipeline {
            pipeline,
            tex_layout,
            // Clamp avoids seams bleeding the opposite edge at cube corners.
            sampler: nearest_sampler(device, wgpu::AddressMode::ClampToEdge),
            uniform,
            uniform_group,
            vbuf,
            faces: Vec::new(),
            _textures: Vec::new(),
        }
    }

    pub fn ready(&self) -> bool {
        self.faces.len() == 6
    }

    pub fn set_faces(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        faces: [(u32, u32, &[u8]); 6],
    ) {
        self.faces.clear();
        self._textures.clear();
        for (w, h, rgba) in faces {
            let tex = create_texture(device, queue, w, h, rgba);
            let view = tex.create_view(&Default::default());
            self.faces
                .push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("panorama face"),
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
                }));
            self._textures.push(tex);
        }
    }

    pub fn prepare(&self, queue: &wgpu::Queue, p: &PanoramaDraw, aspect: f32) {
        let mvp = mul(
            &mul(&perspective(85.0, aspect, 0.05, 10.0), &rot_x(p.pitch)),
            &rot_y(p.yaw),
        );
        let flat: Vec<f32> = mvp.iter().flatten().copied().collect();
        queue.write_buffer(&self.uniform, 0, &f32s_to_bytes(&flat));
    }

    pub fn draw<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>) {
        if !self.ready() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.uniform_group, &[]);
        pass.set_vertex_buffer(0, self.vbuf.slice(..));
        for (i, face) in self.faces.iter().enumerate() {
            pass.set_bind_group(1, face, &[]);
            pass.draw(i as u32 * 6..i as u32 * 6 + 6, 0..1);
        }
    }
}
