//! World pass: chunk-section meshes in three layers (solid, cutout, translucent), fog,
//! frustum culling per section. Vertices are section-local; each draw gets the section's
//! offset from the camera as an instance attribute, so precision doesn't degrade far from
//! the origin.

// Section keys and per-frame draw lists read clearer as tuples here.
#![allow(clippy::type_complexity)]

use crate::gui::{f32s_to_bytes, nearest_sampler};
use std::collections::HashMap;

pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Camera and fog for one frame. `view_proj` is camera-relative (camera at the origin).
#[derive(Clone, Copy, Debug)]
pub struct WorldFrame {
    pub view_proj: [[f32; 4]; 4],
    pub camera: [f64; 3],
    pub fog_color: [f32; 3],
    pub fog_start: f32,
    pub fog_end: f32,
}

/// Section mesh data handed to the renderer: 4 vertices per quad, 20 bytes each, per layer.
pub struct SectionUpload<'a> {
    pub key: (i32, i32, i32),
    pub layers: [&'a [u8]; 3],
}

struct GpuSection {
    buffers: [Option<(wgpu::Buffer, u32)>; 3],
}

pub(crate) struct WorldRenderer {
    pipelines: [wgpu::RenderPipeline; 3],
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    sections: HashMap<(i32, i32, i32), GpuSection>,
    index: wgpu::Buffer,
    index_quads: u32,
    instances: wgpu::Buffer,
    instance_cap: u64,
    depth: Option<(wgpu::TextureView, u32, u32)>,
    cell_uv: f32,
    pub stats: WorldStats,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct WorldStats {
    pub sections: usize,
    pub drawn_sections: usize,
    pub drawn_quads: usize,
    pub gpu_bytes: usize,
}

const SHADER: &str = r#"
struct U {
    view_proj: mat4x4<f32>,
    fog_color: vec4<f32>,
    // fog start, fog end, atlas cell size, unused
    params: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

struct VO {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) tile: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) dist: f32,
};

@vertex
fn vs(@location(0) p: vec4<u32>, @location(1) uv: vec2<u32>, @location(2) tile: vec2<u32>,
      @location(3) color: vec4<f32>, @location(4) offset: vec3<f32>) -> VO {
    let local = vec3<f32>(f32(p.x), f32(p.y), f32(p.z)) / 256.0 - vec3<f32>(8.0);
    let world = local + offset;
    var o: VO;
    o.pos = u.view_proj * vec4<f32>(world, 1.0);
    o.uv = vec2<f32>(f32(uv.x), f32(uv.y)) / 256.0;
    o.tile = vec2<f32>(f32(tile.x), f32(tile.y)) * u.params.z;
    o.color = color;
    o.dist = length(world);
    return o;
}

fn sample(i: VO) -> vec4<f32> {
    // Repeat within the sprite's cell (greedy-merged faces span several tiles).
    let t = clamp(fract(i.uv), vec2<f32>(0.001), vec2<f32>(0.999));
    return textureSampleLevel(atlas, samp, i.tile + t * u.params.z, 0.0) * i.color;
}

fn fog(c: vec3<f32>, dist: f32) -> vec3<f32> {
    let f = clamp((dist - u.params.x) / max(u.params.y - u.params.x, 0.001), 0.0, 1.0);
    return mix(c, u.fog_color.rgb, f);
}

@fragment
fn fs_solid(i: VO) -> @location(0) vec4<f32> {
    let c = sample(i);
    return vec4<f32>(fog(c.rgb, i.dist), 1.0);
}

@fragment
fn fs_cutout(i: VO) -> @location(0) vec4<f32> {
    let c = sample(i);
    if (c.a < 0.5) {
        discard;
    }
    return vec4<f32>(fog(c.rgb, i.dist), 1.0);
}

@fragment
fn fs_translucent(i: VO) -> @location(0) vec4<f32> {
    let c = sample(i);
    return vec4<f32>(fog(c.rgb, i.dist), c.a);
}
"#;

impl WorldRenderer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat, atlas: (u32, u32, &[u8]), cell_px: u32) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("world"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout_bg = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("world"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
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
        let tex = crate::gui::create_texture(device, queue, atlas.0, atlas.1, atlas.2);
        let view = tex.create_view(&Default::default());
        let sampler = nearest_sampler(device, wgpu::AddressMode::ClampToEdge);
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("world uniform"),
            size: 96,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("world"),
            layout: &layout_bg,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&sampler) },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("world"),
            bind_group_layouts: &[&layout_bg],
            push_constant_ranges: &[],
        });
        let vertex_layouts = [
            wgpu::VertexBufferLayout {
                array_stride: 20,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Uint16x4, 1 => Uint16x2, 2 => Uint16x2, 3 => Unorm8x4],
            },
            wgpu::VertexBufferLayout {
                array_stride: 12,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![4 => Float32x3],
            },
        ];
        let make = |fs: &str, blend: Option<wgpu::BlendState>, depth_write: bool, cull: Option<wgpu::Face>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &vertex_layouts,
                },
                primitive: wgpu::PrimitiveState { cull_mode: cull, front_face: wgpu::FrontFace::Ccw, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: depth_write,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview: None,
                cache: None,
            })
        };
        let pipelines = [
            make("fs_solid", None, true, Some(wgpu::Face::Back)),
            // Cutout geometry (plants, leaves) is often single-sided in models; draw both sides.
            make("fs_cutout", None, true, None),
            make("fs_translucent", Some(wgpu::BlendState::ALPHA_BLENDING), false, None),
        ];
        let (index, index_quads) = quad_indices(device, 1 << 16);
        let instance_cap = 4096 * 12;
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("section offsets"),
            size: instance_cap,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        WorldRenderer {
            pipelines,
            uniform,
            bind_group,
            sections: HashMap::new(),
            index,
            index_quads,
            instances,
            instance_cap,
            depth: None,
            cell_uv: cell_px as f32 / atlas.0 as f32,
            stats: WorldStats::default(),
        }
    }

    pub fn upload(&mut self, device: &wgpu::Device, s: &SectionUpload) {
        let mut max_quads = 0;
        let buffers = s.layers.map(|bytes| {
            if bytes.is_empty() {
                return None;
            }
            let quads = (bytes.len() / 80) as u32;
            max_quads = max_quads.max(quads);
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("section"),
                size: bytes.len() as u64,
                usage: wgpu::BufferUsages::VERTEX,
                mapped_at_creation: true,
            });
            buf.slice(..).get_mapped_range_mut().copy_from_slice(bytes);
            buf.unmap();
            Some((buf, quads))
        });
        if max_quads > self.index_quads {
            (self.index, self.index_quads) = quad_indices(device, max_quads.next_power_of_two());
        }
        if buffers.iter().all(Option::is_none) {
            self.sections.remove(&s.key);
        } else {
            self.sections.insert(s.key, GpuSection { buffers });
        }
    }

    pub fn remove_chunk(&mut self, cx: i32, cz: i32) {
        self.sections.retain(|k, _| !(k.0 == cx && k.2 == cz));
    }

    pub fn remove_section(&mut self, key: (i32, i32, i32)) {
        self.sections.remove(&key);
    }

    pub fn clear(&mut self) {
        self.sections.clear();
    }

    pub fn ensure_depth(&mut self, device: &wgpu::Device, w: u32, h: u32) {
        if !matches!(self.depth, Some((_, dw, dh)) if dw == w && dh == h) {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("depth"),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            self.depth = Some((tex.create_view(&Default::default()), w, h));
        }
    }

    pub fn depth(&self) -> Option<&wgpu::TextureView> {
        self.depth.as_ref().map(|d| &d.0)
    }

    /// Cull, sort and write per-frame data. Returns the draw order (section key, instance index).
    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, f: &WorldFrame) -> Vec<((i32, i32, i32), u32)> {
        let mut u = Vec::with_capacity(24);
        u.extend(f.view_proj.iter().flatten());
        u.extend([f.fog_color[0], f.fog_color[1], f.fog_color[2], 1.0]);
        u.extend([f.fog_start, f.fog_end, self.cell_uv, 0.0]);
        queue.write_buffer(&self.uniform, 0, &f32s_to_bytes(&u));

        let planes = frustum_planes(&f.view_proj);
        let mut visible: Vec<((i32, i32, i32), [f32; 3], f32)> = self
            .sections
            .keys()
            .filter_map(|&k| {
                let o = [
                    (k.0 as f64 * 16.0 - f.camera[0]) as f32,
                    (k.1 as f64 * 16.0 - f.camera[1]) as f32,
                    (k.2 as f64 * 16.0 - f.camera[2]) as f32,
                ];
                let c = [o[0] + 8.0, o[1] + 8.0, o[2] + 8.0];
                let dist2 = c[0] * c[0] + c[1] * c[1] + c[2] * c[2];
                let far = f.fog_end + 14.0;
                if dist2 > far * far || !aabb_visible(&planes, o, [o[0] + 16.0, o[1] + 16.0, o[2] + 16.0]) {
                    return None;
                }
                Some((k, o, dist2))
            })
            .collect();
        // Back to front (translucent needs it; opaque pays nothing for it).
        visible.sort_by(|a, b| b.2.total_cmp(&a.2));
        let bytes = (visible.len() * 12) as u64;
        if bytes > self.instance_cap {
            self.instance_cap = bytes.next_power_of_two();
            self.instances = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("section offsets"),
                size: self.instance_cap,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        let data: Vec<f32> = visible.iter().flat_map(|v| v.1).collect();
        if !data.is_empty() {
            queue.write_buffer(&self.instances, 0, &f32s_to_bytes(&data));
        }
        self.stats.sections = self.sections.len();
        self.stats.drawn_sections = visible.len();
        self.stats.gpu_bytes = self.sections.values().flat_map(|s| s.buffers.iter().flatten()).map(|(_, q)| *q as usize * 80).sum();
        self.stats.drawn_quads = visible
            .iter()
            .filter_map(|v| self.sections.get(&v.0))
            .flat_map(|s| s.buffers.iter().flatten())
            .map(|(_, q)| *q as usize)
            .sum();
        visible.iter().enumerate().map(|(i, v)| (v.0, i as u32)).collect()
    }

    pub fn draw<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>, order: &[((i32, i32, i32), u32)]) {
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_index_buffer(self.index.slice(..), wgpu::IndexFormat::Uint32);
        pass.set_vertex_buffer(1, self.instances.slice(..));
        for layer in 0..3 {
            pass.set_pipeline(&self.pipelines[layer]);
            // Opaque layers front to back helps early depth rejection; translucent back to front.
            let iter: Box<dyn Iterator<Item = &((i32, i32, i32), u32)>> =
                if layer == 2 { Box::new(order.iter()) } else { Box::new(order.iter().rev()) };
            for (key, inst) in iter {
                if let Some((buf, n)) = self.sections.get(key).and_then(|s| s.buffers[layer].as_ref()) {
                    pass.set_vertex_buffer(0, buf.slice(..));
                    pass.draw_indexed(0..n * 6, 0, *inst..*inst + 1);
                }
            }
        }
    }
}

fn quad_indices(device: &wgpu::Device, quads: u32) -> (wgpu::Buffer, u32) {
    let mut data = Vec::with_capacity(quads as usize * 6 * 4);
    for q in 0..quads {
        let b = q * 4;
        for i in [b, b + 1, b + 2, b, b + 2, b + 3] {
            data.extend(i.to_ne_bytes());
        }
    }
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("quad indices"),
        size: data.len() as u64,
        usage: wgpu::BufferUsages::INDEX,
        mapped_at_creation: true,
    });
    buf.slice(..).get_mapped_range_mut().copy_from_slice(&data);
    buf.unmap();
    (buf, quads)
}

/// Planes (a, b, c, d) with inside where a*x + b*y + c*z + d >= 0, from a column-major matrix.
fn frustum_planes(m: &[[f32; 4]; 4]) -> [[f32; 4]; 5] {
    let row = |r: usize| [m[0][r], m[1][r], m[2][r], m[3][r]];
    let (r0, r1, r2, r3) = (row(0), row(1), row(2), row(3));
    let add = |a: [f32; 4], b: [f32; 4]| [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]];
    let sub = |a: [f32; 4], b: [f32; 4]| [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]];
    // Left, right, bottom, top, near (depth 0..1). Far is handled by the distance check.
    [add(r3, r0), sub(r3, r0), add(r3, r1), sub(r3, r1), r2]
}

fn aabb_visible(planes: &[[f32; 4]; 5], lo: [f32; 3], hi: [f32; 3]) -> bool {
    planes.iter().all(|p| {
        // The corner farthest along the plane normal.
        let x = if p[0] >= 0.0 { hi[0] } else { lo[0] };
        let y = if p[1] >= 0.0 { hi[1] } else { lo[1] };
        let z = if p[2] >= 0.0 { hi[2] } else { lo[2] };
        p[0] * x + p[1] * y + p[2] * z + p[3] >= 0.0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frustum_culls_behind_camera() {
        // Identity-ish perspective looking down -Z (column-major).
        let f = 1.0 / (35f32.to_radians()).tan();
        let (near, far) = (0.05f32, 500.0f32);
        let m = [[f, 0.0, 0.0, 0.0], [0.0, f, 0.0, 0.0], [0.0, 0.0, far / (near - far), -1.0], [0.0, 0.0, near * far / (near - far), 0.0]];
        let p = frustum_planes(&m);
        assert!(aabb_visible(&p, [-1.0, -1.0, -20.0], [1.0, 1.0, -18.0]), "in front");
        assert!(!aabb_visible(&p, [-1.0, -1.0, 18.0], [1.0, 1.0, 20.0]), "behind");
        assert!(!aabb_visible(&p, [200.0, -1.0, -20.0], [210.0, 1.0, -18.0]), "far right");
        assert!(aabb_visible(&p, [-8.0, -8.0, -8.0], [8.0, 8.0, 8.0]), "around the camera");
    }
}
