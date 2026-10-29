//! World pass: chunk-section meshes in three layers (solid, cutout, translucent), fog,
//! frustum culling per section.
//!
//! Section data lives in two pooled buffers instead of one buffer per section (Metal rounds
//! every buffer up to a page): merged full faces as 12-byte records the vertex shader
//! expands (drawn instanced, one instance per face), other quads as 16-byte vertices.
//! Vertices are section-local; each draw gets the section's offset from the camera through a
//! dynamic uniform, so precision doesn't degrade far from the origin.

// Section keys and per-frame draw lists read clearer as tuples here.
#![allow(clippy::type_complexity)]

use crate::gui::{f32s_to_bytes, nearest_sampler};
use std::collections::HashMap;

pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// All faces of a section see each other.
const ALL_VISIBLE: u64 = (1 << 36) - 1;

/// Atlas cells the animation table covers (cell indices are 12 bits).
const ANIM_CELLS: u32 = 4096;

/// Bytes per merged-face record and per other quad (4 vertices × 16 bytes).
const FACE_BYTES: u64 = 20;
const QUAD_BYTES: u64 = 64;

/// Camera and fog for one frame. `view_proj` is camera-relative (camera at the origin).
#[derive(Clone, Debug)]
pub struct WorldFrame {
    pub view_proj: [[f32; 4]; 4],
    pub camera: [f64; 3],
    pub fog_color: [f32; 3],
    pub fog_start: f32,
    pub fog_end: f32,
    /// Cylindrical fog distance (terrain in air) rather than spherical (inside fluids).
    pub fog_cylinder: bool,
    /// Fog start and end for the sky.
    pub sky_fog: [f32; 2],
    /// Render distance in chunks (the occlusion walk's range).
    pub render_distance: i32,
    /// New lightmap pixels (16x16 RGBA, block light along x, sky light along y), if changed.
    pub lightmap: Option<Vec<u8>>,
    /// Boxes to outline (the targeted block), camera-relative: min x, y, z, max x, y, z.
    pub outline: Vec<[f32; 6]>,
    /// Entity triangles this frame, grouped by texture (see `Renderer::upload_entity_texture`).
    pub entities: Vec<EntityBatch>,
    /// The first-person hand and held item, in view space, drawn after everything with the
    /// depth buffer cleared (`GameRenderer.renderItemInHand`).
    pub hand: Vec<EntityBatch>,
    /// The hand's projection (column-major), including view bobbing.
    pub hand_proj: [[f32; 4]; 4],
    /// Rain and snow triangles (`mc_app` weather vertices, 28 bytes each).
    pub weather: [Vec<u8>; 2],
    /// The overworld sky, drawn behind everything (none in the Nether).
    pub sky: Option<crate::SkyFrame>,
    pub clouds: Option<crate::CloudFrame>,
}

/// Triangles sharing one entity texture: `mc_mesh::entity::EntityVertex` as bytes (24 each:
/// camera-relative position, UV, colour).
#[derive(Clone, Debug, Default)]
pub struct EntityBatch {
    pub texture: u32,
    pub vertices: Vec<u8>,
    /// Alpha-blended without depth writes, drawn after the opaque batches in order.
    pub translucent: bool,
    /// Added to what is behind (`RenderType.lightning`), drawn last, writing depth.
    pub additive: bool,
}

const ENTITY_SHADER: &str = r#"
struct U {
    view_proj: mat4x4<f32>,
    fog_color: vec4<f32>,
    params: vec4<f32>,
    screen: vec4<f32>,
    // x: 1 for cylindrical fog distance, 0 for spherical
    extra: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: U;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VO {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) dist: f32,
};

@vertex
fn vs(@location(0) p: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) c: vec4<f32>) -> VO {
    var o: VO;
    o.pos = u.view_proj * vec4<f32>(p, 1.0);
    o.uv = uv;
    o.color = c;
    o.dist = select(length(p), max(length(p.xz), abs(p.y)), u.extra.x > 0.5);
    return o;
}

// RenderType.entityCutoutNoCull: alpha below 0.1 is cut out.
@fragment
fn fs(i: VO) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, i.uv) * i.color;
    if (c.a < 0.1) {
        discard;
    }
    // linear_fog: smoothstep between start and end, as for terrain.
    var f = 0.0;
    if (i.dist > u.params.x) {
        f = select(1.0, smoothstep(u.params.x, u.params.y, i.dist), i.dist < u.params.y);
    }
    return vec4<f32>(mix(c.rgb, u.fog_color.rgb, f), 1.0);
}

// Blended entity layers keep their alpha.
@fragment
fn fs_blend(i: VO) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, i.uv) * i.color;
    if (c.a < 0.1) {
        discard;
    }
    var f = 0.0;
    if (i.dist > u.params.x) {
        f = select(1.0, smoothstep(u.params.x, u.params.y, i.dist), i.dist < u.params.y);
    }
    return vec4<f32>(mix(c.rgb, u.fog_color.rgb, f), c.a);
}
"#;

const WEATHER_SHADER: &str = r#"
struct U {
    view_proj: mat4x4<f32>,
    fog_color: vec4<f32>,
    params: vec4<f32>,
    screen: vec4<f32>,
    extra: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(3) var lightmap: texture_2d<f32>;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VO {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) dist: f32,
};

// rendertype particle: the lightmap texel at UV2 / 16, no filtering.
@vertex
fn vs(@location(0) p: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) c: vec4<f32>, @location(3) light: vec2<u32>) -> VO {
    var o: VO;
    o.pos = u.view_proj * vec4<f32>(p, 1.0);
    o.uv = uv;
    let l = textureLoad(lightmap, vec2<i32>(i32(light.x / 16u), i32(light.y / 16u)), 0);
    o.color = c * vec4<f32>(l.rgb, 1.0);
    o.dist = select(length(p), max(length(p.xz), abs(p.y)), u.extra.x > 0.5);
    return o;
}

@fragment
fn fs(i: VO) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, i.uv) * i.color;
    if (c.a < 0.1) {
        discard;
    }
    var f = 0.0;
    if (i.dist > u.params.x) {
        f = select(1.0, smoothstep(u.params.x, u.params.y, i.dist), i.dist < u.params.y);
    }
    return vec4<f32>(mix(c.rgb, u.fog_color.rgb, f), c.a);
}
"#;

/// Section mesh data handed to the renderer (`mc_mesh::SectionMesh` as bytes): merged faces
/// for the solid and cutout layers, and other quads for all three layers.
pub struct SectionUpload<'a> {
    pub key: (i32, i32, i32),
    pub faces: [&'a [u8]; 2],
    pub quads: [&'a [u8]; 3],
    /// Which faces see each other through the section (`mc_mesh::mesher::visibility`).
    pub visibility: u64,
}

/// A section's ranges in the pools: (first unit, unit count).
#[derive(Default)]
struct GpuSection {
    faces: [Option<(u32, u32)>; 2],
    quads: [Option<(u32, u32)>; 3],
    /// The translucent quads as uploaded, kept for re-sorting as the camera moves.
    translucent: Vec<u8>,
}

/// First-fit allocator over `0..cap` units.
struct FreeList {
    cap: u32,
    /// Free ranges (start, len), sorted by start and coalesced.
    free: Vec<(u32, u32)>,
    used: u32,
}

impl FreeList {
    fn new(cap: u32) -> FreeList {
        FreeList {
            cap,
            free: vec![(0, cap)],
            used: 0,
        }
    }

    fn alloc(&mut self, n: u32) -> Option<u32> {
        let k = self.free.iter().position(|&(_, len)| len >= n)?;
        let (start, len) = self.free[k];
        if len == n {
            self.free.remove(k);
        } else {
            self.free[k] = (start + n, len - n);
        }
        self.used += n;
        Some(start)
    }

    /// Extend the range to `cap` units.
    fn grow(&mut self, cap: u32) {
        let old = self.cap;
        self.cap = cap;
        self.release(old, cap - old);
    }

    fn free(&mut self, start: u32, n: u32) {
        self.used -= n;
        self.release(start, n);
    }

    fn release(&mut self, start: u32, n: u32) {
        let k = self.free.partition_point(|&(s, _)| s < start);
        self.free.insert(k, (start, n));
        if k + 1 < self.free.len() && start + n == self.free[k + 1].0 {
            self.free[k].1 += self.free[k + 1].1;
            self.free.remove(k + 1);
        }
        if k > 0 && self.free[k - 1].0 + self.free[k - 1].1 == start {
            self.free[k - 1].1 += self.free[k].1;
            self.free.remove(k);
        }
    }

    fn clear(&mut self) {
        *self = FreeList::new(self.cap);
    }
}

/// One large GPU buffer shared by all sections, allocated in fixed-size units. Grows by half
/// again when full, copying the old contents on the GPU.
struct Arena {
    buf: wgpu::Buffer,
    label: &'static str,
    unit: u64,
    list: FreeList,
}

impl Arena {
    fn new(device: &wgpu::Device, label: &'static str, unit: u64, cap: u32) -> Arena {
        Arena {
            buf: Self::buffer(device, label, unit * cap as u64),
            label,
            unit,
            list: FreeList::new(cap),
        }
    }

    fn buffer(device: &wgpu::Device, label: &'static str, size: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage: wgpu::BufferUsages::VERTEX
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    }

    fn grow(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, need: u32) {
        let old = self.list.cap;
        let cap = (old + old / 2).max(old + need);
        let buf = Self::buffer(device, self.label, cap as u64 * self.unit);
        // Pending queue writes to the old buffer land before this copy executes.
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some(self.label),
        });
        enc.copy_buffer_to_buffer(&self.buf, 0, &buf, 0, old as u64 * self.unit);
        queue.submit([enc.finish()]);
        self.list.grow(cap);
        self.buf = buf;
    }

    /// Allocate and fill a range; `None` for empty data.
    fn put(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bytes: &[u8],
    ) -> Option<(u32, u32)> {
        let n = (bytes.len() as u64 / self.unit) as u32;
        if n == 0 {
            return None;
        }
        let start = match self.list.alloc(n) {
            Some(s) => s,
            None => {
                self.grow(device, queue, n);
                self.list.alloc(n).expect("arena grown to fit")
            }
        };
        queue.write_buffer(&self.buf, start as u64 * self.unit, bytes);
        Some((start, n))
    }

    fn free(&mut self, (start, n): (u32, u32)) {
        self.list.free(start, n);
    }

    fn bytes(&self) -> (usize, usize) {
        (
            (self.list.used as u64 * self.unit) as usize,
            (self.list.cap as u64 * self.unit) as usize,
        )
    }
}

pub(crate) struct WorldRenderer {
    face_pipelines: [wgpu::RenderPipeline; 2],
    quad_pipelines: [wgpu::RenderPipeline; 3],
    line_pipeline: wgpu::RenderPipeline,
    /// Outline edges for this frame (two points each).
    line_buf: wgpu::Buffer,
    line_count: u32,
    entity_pipeline: wgpu::RenderPipeline,
    entity_blend_pipeline: wgpu::RenderPipeline,
    entity_add_pipeline: wgpu::RenderPipeline,
    entity_tex_layout: wgpu::BindGroupLayout,
    entity_sampler: wgpu::Sampler,
    entity_textures: Vec<wgpu::BindGroup>,
    entity_buf: wgpu::Buffer,
    weather_pipeline: wgpu::RenderPipeline,
    /// Rain and snow textures (repeating), once set.
    weather_textures: Option<[wgpu::BindGroup; 2]>,
    weather_buf: wgpu::Buffer,
    /// Vertex counts of rain and snow this frame.
    weather_counts: [u32; 2],
    /// (texture, first vertex, vertex count) for this frame.
    /// (texture, first vertex, count, blend mode), opaque batches first.
    entity_draws: Vec<(u32, u32, u32, u8)>,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// The first-person hand: its own projection (no fog), vertices and draws.
    hand_uniform: wgpu::Buffer,
    hand_bind_group: wgpu::BindGroup,
    hand_buf: wgpu::Buffer,
    hand_draws: Vec<(u32, u32, u32, u8)>,
    offsets_layout: wgpu::BindGroupLayout,
    offsets: wgpu::Buffer,
    offsets_group: wgpu::BindGroup,
    offset_stride: u64,
    offset_slots: u64,
    sections: HashMap<(i32, i32, i32), GpuSection>,
    /// Camera position of the last translucency re-sort (`LevelRenderer.xTransparentOld`),
    /// and the latest camera position, which new sections are sorted for.
    sorted_at: Option<[f64; 3]>,
    camera: Option<[f64; 3]>,
    /// Meshed chunk columns and their sections' visibility, for occlusion culling.
    columns: HashMap<(i32, i32), crate::occlusion::Column>,
    /// The last occlusion walk, and the camera section and distance it was made for; like
    /// vanilla, it's redone when either changes or a section's visibility does.
    reachable: Vec<crate::occlusion::Key>,
    reachable_for: Option<([i32; 3], i32)>,
    face_arena: Arena,
    quad_arena: Arena,
    index: wgpu::Buffer,
    index_quads: u32,
    depth: Option<(wgpu::TextureView, u32, u32)>,
    /// Atlas cell size in normalised coordinates (width, height).
    cell_uv: [f32; 2],
    atlas_cols: f32,
    /// Per atlas cell: frame cells shown and their blend (`mc_mesh::atlas::AnimationFrame`).
    anim_table: Vec<u32>,
    anim_buf: wgpu::Buffer,
    lightmap: wgpu::Texture,
    pub stats: WorldStats,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct WorldStats {
    pub sections: usize,
    pub drawn_sections: usize,
    pub drawn_quads: usize,
    /// Bytes of section data in use, and allocated in the pools.
    pub gpu_bytes: usize,
    pub gpu_capacity: usize,
}

const SHADER: &str = r#"
struct U {
    view_proj: mat4x4<f32>,
    fog_color: vec4<f32>,
    // fog start, fog end, atlas cell width (normalised), atlas columns
    params: vec4<f32>,
    // viewport width and height in pixels, outline width in pixels, atlas cell height
    screen: vec4<f32>,
    // x: 1 for cylindrical fog distance, 0 for spherical
    extra: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var lightmap: texture_2d<f32>;
@group(0) @binding(4) var lightmap_samp: sampler;
// Per atlas cell (four per vector): frame cell a | frame cell b << 12 | blend << 24.
@group(0) @binding(5) var<uniform> anim: array<vec4<u32>, 1024>;

struct Section {
    offset: vec4<f32>,
};
@group(1) @binding(0) var<uniform> section: Section;

struct VO {
    @builtin(position) pos: vec4<f32>,
    // Texture coordinates in cells from the sprite's corner.
    @location(0) uv: vec2<f32>,
    // The sprite's top-left corner in the atlas.
    @location(1) tile: vec2<f32>,
    @location(2) color: vec4<f32>,
    // Fog distance (vanilla's cylindrical shape for terrain).
    @location(3) dist: f32,
    // x: repeat within one cell (merged faces), y: sprite size in cells, z: 1 = no mipmaps,
    // w: texture transform (mesher::uv_transform).
    @location(4) @interpolate(flat) flags: vec4<f32>,
    // Animated sprites: the next frame's corner and how far to blend towards it.
    @location(5) @interpolate(flat) anim: vec3<f32>,
};

// minecraft_sample_lightmap: the 16x16 lightmap, filtered, at (block, sky) / 256.
fn lightmap_color(block: u32, sky: u32) -> vec3<f32> {
    let uv = clamp(vec2<f32>(f32(block), f32(sky)) / 256.0, vec2<f32>(0.5 / 16.0), vec2<f32>(15.5 / 16.0));
    return textureSampleLevel(lightmap, lightmap_samp, uv, 0.0).rgb;
}

fn finish(local: vec3<f32>, uv: vec2<f32>, cell: u32, rgb: vec3<f32>, block: u32, sky: u32, flags: vec4<f32>) -> VO {
    let world = local + section.offset.xyz;
    let cols = u32(u.params.w);
    var o: VO;
    o.pos = u.view_proj * vec4<f32>(world, 1.0);
    o.uv = uv;
    let e = anim[cell >> 2u][cell & 3u];
    let a = e & 4095u;
    let b = (e >> 12u) & 4095u;
    o.tile = vec2<f32>(f32(a % cols) * u.params.z, f32(a / cols) * u.screen.w);
    o.anim = vec3<f32>(f32(b % cols) * u.params.z, f32(b / cols) * u.screen.w, f32(e >> 24u) / 255.0);
    o.color = vec4<f32>(rgb * lightmap_color(block, sky), 1.0);
    // fog_distance with FogShape.CYLINDER or SPHERE.
    o.dist = select(length(world), max(length(world.xz), abs(world.y)), u.extra.x > 0.5);
    o.flags = flags;
    return o;
}

// Other quads: mc_mesh::QuadVertex.
@vertex
fn vs_quad(@location(0) p: vec4<u32>, @location(1) tex: u32, @location(2) c: vec4<f32>) -> VO {
    let local = vec3<f32>(f32(p.x), f32(p.y), f32(p.z)) / 256.0 - vec3<f32>(8.0);
    let span = f32((tex >> 30u) + 1u);
    let uv = vec2<f32>(f32((tex >> 12u) & 511u), f32((tex >> 21u) & 511u)) / 256.0 * span;
    let flags = vec4<f32>(0.0, span, select(0.0, 1.0, c.a < 0.5), 0.0);
    return finish(local, uv, tex & 4095u, c.rgb, p.w & 255u, p.w >> 8u, flags);
}

// Merged faces: mc_mesh::FaceQuad, one instance each, six vertices. Mirrors
// mc_mesh::mesher::expand_face.
@vertex
fn vs_face(@builtin(vertex_index) vi: u32, @location(0) f: vec4<u32>, @location(1) f4: u32) -> VO {
    let w0 = f.x;
    let dir = (w0 >> 20u) & 7u;
    // Per direction (down, up, north, south, west, east): face axis, corner table
    // (mesher::FACE_CORNERS) and the default UV layout (u axis, u flipped, v axis, v flipped).
    var axis = array<u32, 6>(1u, 1u, 2u, 2u, 0u, 0u);
    var corners = array<u32, 6>(2628u, 2034u, 1035u, 3942u, 3330u, 1647u);
    var uaxis = array<u32, 6>(0u, 0u, 0u, 0u, 2u, 2u);
    var uflip = array<bool, 6>(false, false, true, false, false, true);
    var vaxis = array<u32, 6>(2u, 2u, 1u, 1u, 1u, 1u);
    var vflip = array<bool, 6>(true, false, true, true, true, true);
    let a = axis[dir];
    // The two other axes in order: x before y before z.
    let ba = select(0u, 1u, a == 0u);
    let ca = select(2u, 1u, a == 2u);
    var lo = vec3<f32>(f32(w0 & 15u), f32((w0 >> 4u) & 15u), f32((w0 >> 8u) & 15u));
    var hi = lo;
    hi[ba] = hi[ba] + f32(((w0 >> 12u) & 15u) + 1u);
    hi[ca] = hi[ca] + f32(((w0 >> 16u) & 15u) + 1u);
    let plane = lo[a] + select(0.0, 1.0, (dir & 1u) == 1u);
    lo[a] = plane;
    hi[a] = plane;
    // Two triangles: corners 0 1 2 and 0 2 3.
    let corner = (0x320210u >> (vi * 4u)) & 15u;
    let bits = (corners[dir] >> (3u * corner)) & 7u;
    let p = select(lo, hi, vec3<bool>((bits & 1u) != 0u, (bits & 2u) != 0u, (bits & 4u) != 0u));
    let ua = uaxis[dir];
    let va = vaxis[dir];
    let tu = select(p[ua] - lo[ua], hi[ua] - p[ua], uflip[dir]);
    let tv = select(p[va] - lo[va], hi[va] - p[va], vflip[dir]);
    // This corner's brightness and light (sky / 4 | block / 4 << 6).
    let bright = f32((f.w >> (8u * corner)) & 255u) / 255.0;
    var lights = array<u32, 4>((f.z >> 12u) & 4095u, (f.z >> 24u) | ((f4 & 15u) << 8u), (f4 >> 4u) & 4095u, (f4 >> 16u) & 4095u);
    let light = lights[corner];
    let tint = vec3<f32>(f32((f.y >> 16u) & 255u), f32((f.y >> 8u) & 255u), f32(f.y & 255u)) / 255.0;
    let flags = vec4<f32>(1.0, 1.0, f32((w0 >> 23u) & 1u), f32((w0 >> 24u) & 7u));
    return finish(p, vec2<f32>(tu, tv), f.z & 4095u, tint * bright, ((light >> 6u) & 63u) * 4u, (light & 63u) * 4u, flags);
}

// The block atlas: nearest texels, linear between mipmap levels (vanilla's
// GL_NEAREST_MIPMAP_LINEAR). Coordinates stay inside the sprite, so merged faces can repeat
// it and mipmaps never bleed into neighbours; the level comes from the unwrapped coordinates.
// mesher::uv_transform: mirror u, then quarter turns.
fn uv_transform(t: u32, uv: vec2<f32>) -> vec2<f32> {
    var c = uv;
    if ((t & 4u) != 0u) {
        c.x = 1.0 - c.x;
    }
    for (var k = 0u; k < (t & 3u); k++) {
        c = vec2<f32>(1.0 - c.y, c.x);
    }
    return c;
}

fn sample(i: VO) -> vec4<f32> {
    let cell = vec2<f32>(u.params.z, u.screen.w);
    let smooth_uv = i.tile + i.uv * cell;
    let grad = select(1.0, 0.0, i.flags.z > 0.5);
    let dx = dpdx(smooth_uv) * grad;
    let dy = dpdy(smooth_uv) * grad;
    let t = uv_transform(u32(i.flags.w), select(i.uv, fract(i.uv), i.flags.x > 0.5));
    let inside = clamp(t, vec2<f32>(0.0005), vec2<f32>(i.flags.y - 0.0005));
    var c = textureSampleGrad(atlas, samp, i.tile + inside * cell, dx, dy);
    if (i.anim.z > 0.0) {
        // InterpolationData: colour channels blend, alpha stays this frame's.
        let next = textureSampleGrad(atlas, samp, i.anim.xy + inside * cell, dx, dy);
        c = vec4<f32>(mix(c.rgb, next.rgb, i.anim.z), c.a);
    }
    return c * i.color;
}

// linear_fog: smoothstep between start and end.
fn fog(c: vec3<f32>, dist: f32) -> vec3<f32> {
    if (dist <= u.params.x) {
        return c;
    }
    let f = select(1.0, smoothstep(u.params.x, u.params.y, dist), dist < u.params.y);
    return mix(c, u.fog_color.rgb, f * u.fog_color.a);
}

@fragment
fn fs_solid(i: VO) -> @location(0) vec4<f32> {
    let c = sample(i);
    return vec4<f32>(fog(c.rgb, i.dist), 1.0);
}

// rendertype_cutout_mipped discards below 0.5 alpha, rendertype_cutout (no mipmaps) below 0.1.
@fragment
fn fs_cutout(i: VO) -> @location(0) vec4<f32> {
    let c = sample(i);
    if (c.a < select(0.5, 0.1, i.flags.z > 0.5)) {
        discard;
    }
    return vec4<f32>(fog(c.rgb, i.dist), 1.0);
}

@fragment
fn fs_translucent(i: VO) -> @location(0) vec4<f32> {
    let c = sample(i);
    return vec4<f32>(fog(c.rgb, i.dist), c.a);
}

// Block outline edges: each instance is one edge, expanded to a screen-space quad of the
// outline width. Pulled slightly toward the camera like vanilla's view-offset layering.
@vertex
fn vs_line(@builtin(vertex_index) vi: u32, @location(0) a: vec3<f32>, @location(1) b: vec3<f32>) -> @builtin(position) vec4<f32> {
    var pa = u.view_proj * vec4<f32>(a * 0.99975586, 1.0);
    var pb = u.view_proj * vec4<f32>(b * 0.99975586, 1.0);
    // Clip the edge where it crosses behind the near plane.
    let near = 0.01;
    if (pa.w < near) {
        pa = mix(pa, pb, (near - pa.w) / (pb.w - pa.w));
    }
    if (pb.w < near) {
        pb = mix(pb, pa, (near - pb.w) / (pa.w - pb.w));
    }
    let sa = pa.xy / pa.w;
    let sb = pb.xy / pb.w;
    var dir = (sb - sa) * u.screen.xy;
    if (dot(dir, dir) < 1e-6) {
        dir = vec2<f32>(1.0, 0.0);
    }
    dir = normalize(dir);
    let n = vec2<f32>(-dir.y, dir.x) * u.screen.z / u.screen.xy;
    // Two triangles: (start, -), (end, -), (end, +), (start, -), (end, +), (start, +).
    let end = (0x16u >> vi) & 1u;
    let side = select(-1.0, 1.0, ((0x34u >> vi) & 1u) == 1u);
    let p = select(pa, pb, end == 1u);
    return vec4<f32>(p.xy + n * side * p.w, p.z, p.w);
}

@fragment
fn fs_line() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, 0.4);
}
"#;

impl WorldRenderer {
    /// `atlas` holds the block atlas at every mipmap level (RGBA8), level 0 first.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        atlas: &[(u32, u32, &[u8])],
        cell_px: u32,
    ) -> Self {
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
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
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
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let offsets_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("section offsets"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(16),
                },
                count: None,
            }],
        });
        let atlas_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("block atlas"),
            size: wgpu::Extent3d {
                width: atlas[0].0,
                height: atlas[0].1,
                depth_or_array_layers: 1,
            },
            mip_level_count: atlas.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (level, &(w, h, rgba)) in atlas.iter().enumerate() {
            write_region(queue, &atlas_tex, level as u32, 0, 0, w, h, rgba);
        }
        let view = atlas_tex.create_view(&Default::default());
        // Vanilla's block atlas: GL_NEAREST_MIPMAP_LINEAR, nearest magnification.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("block atlas"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        // The lightmap: 16x16 with linear filtering (LightTexture.turnOnLightLayer), full
        // bright until the first update.
        let lightmap = crate::gui::create_texture(device, queue, 16, 16, &[255; 16 * 16 * 4]);
        let lightmap_view = lightmap.create_view(&Default::default());
        let lightmap_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("lightmap"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("world uniform"),
            size: 128,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let hand_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hand uniform"),
            size: 128,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Animated sprites: per atlas cell, the frame cells shown and their blend; every cell
        // starts out showing itself.
        let anim_table: Vec<u32> = (0..ANIM_CELLS).map(|c| c | c << 12).collect();
        let anim_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("animation table"),
            size: ANIM_CELLS as u64 * 4,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(
            &anim_buf,
            0,
            &anim_table
                .iter()
                .flat_map(|v| v.to_ne_bytes())
                .collect::<Vec<u8>>(),
        );
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("world"),
            layout: &layout_bg,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&lightmap_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&lightmap_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: anim_buf.as_entire_binding(),
                },
            ],
        });
        let hand_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hand"),
            layout: &layout_bg,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: hand_uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&lightmap_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&lightmap_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: anim_buf.as_entire_binding(),
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("world"),
            bind_group_layouts: &[&layout_bg, &offsets_layout],
            push_constant_ranges: &[],
        });
        let quad_layout = [wgpu::VertexBufferLayout {
            array_stride: QUAD_BYTES / 4,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Uint16x4, 1 => Uint32, 2 => Unorm8x4],
        }];
        let face_layout = [wgpu::VertexBufferLayout {
            array_stride: FACE_BYTES,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0 => Uint32x4, 1 => Uint32],
        }];
        let make = |vs: &str,
                    buffers: &[wgpu::VertexBufferLayout],
                    fs: &str,
                    blend: Option<wgpu::BlendState>,
                    depth_write: bool,
                    cull: Option<wgpu::Face>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState {
                    cull_mode: cull,
                    front_face: wgpu::FrontFace::Ccw,
                    ..Default::default()
                },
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
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview: None,
                cache: None,
            })
        };
        // Vanilla culls back faces in every terrain layer; models seen from both sides (plants,
        // fluid surfaces) carry both faces.
        let back = Some(wgpu::Face::Back);
        let face_pipelines = [
            make("vs_face", &face_layout, "fs_solid", None, true, back),
            make("vs_face", &face_layout, "fs_cutout", None, true, back),
        ];
        let quad_pipelines = [
            make("vs_quad", &quad_layout, "fs_solid", None, true, back),
            make("vs_quad", &quad_layout, "fs_cutout", None, true, back),
            make(
                "vs_quad",
                &quad_layout,
                "fs_translucent",
                Some(wgpu::BlendState::ALPHA_BLENDING),
                // RenderType.translucent writes depth (clouds and rain behind glass and water
                // are hidden, as in vanilla's non-Fabulous modes).
                true,
                back,
            ),
        ];
        let line_layout = [wgpu::VertexBufferLayout {
            array_stride: 24,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
        }];
        let line_pipeline = make(
            "vs_line",
            &line_layout,
            "fs_line",
            Some(wgpu::BlendState::ALPHA_BLENDING),
            false,
            None,
        );
        let line_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("outline edges"),
            size: 24 * 12 * 16,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let entity_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("entities"),
            source: wgpu::ShaderSource::Wgsl(ENTITY_SHADER.into()),
        });
        let entity_tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("entity texture"),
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
        let entity_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("entities"),
            bind_group_layouts: &[&layout_bg, &entity_tex_layout],
            push_constant_ranges: &[],
        });
        let entity_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("entities"),
            layout: Some(&entity_layout),
            vertex: wgpu::VertexState {
                module: &entity_module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: 24,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Unorm8x4],
                }],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &entity_module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview: None,
            cache: None,
        });
        // RenderType.entityNoOutline / entityTranslucent: blended over what is drawn, no depth
        // writes (banner patterns on their flag).
        let entity_blend_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("entities blended"),
            layout: Some(&entity_layout),
            vertex: wgpu::VertexState {
                module: &entity_module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: 24,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Unorm8x4],
                }],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &entity_module,
                entry_point: Some("fs_blend"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview: None,
            cache: None,
        });
        // LIGHTNING_TRANSPARENCY: blendFunc(SRC_ALPHA, ONE), writing depth.
        let entity_add_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("entities additive"),
            layout: Some(&entity_layout),
            vertex: wgpu::VertexState {
                module: &entity_module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: 24,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Unorm8x4],
                }],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &entity_module,
                entry_point: Some("fs_blend"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::SrcAlpha,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent::OVER,
                    }), write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview: None,
            cache: None,
        });
        // Weather: blended, depth-tested but not written, both sides (renderSnowAndRain).
        let weather_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("weather"),
            source: wgpu::ShaderSource::Wgsl(WEATHER_SHADER.into()),
        });
        let weather_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("weather"),
            layout: Some(&entity_layout),
            vertex: wgpu::VertexState {
                module: &weather_module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: 28,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Unorm8x4, 3 => Uint16x2],
                }],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &weather_module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview: None,
            cache: None,
        });
        let weather_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("weather vertices"),
            size: 21 * 21 * 6 * 28 * 2,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let entity_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("entity vertices"),
            size: 1 << 20,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let (index, index_quads) = quad_indices(device, 1 << 12);
        let align = device.limits().min_uniform_buffer_offset_alignment as u64;
        let offset_stride = 16u64.div_ceil(align) * align;
        let offset_slots = 1024;
        let offsets = Self::offsets_buffer(device, offset_stride * offset_slots);
        let offsets_group = Self::offsets_group(device, &offsets_layout, &offsets);
        WorldRenderer {
            face_pipelines,
            quad_pipelines,
            line_pipeline,
            line_buf,
            line_count: 0,
            entity_pipeline,
            entity_blend_pipeline,
            entity_add_pipeline,
            entity_tex_layout,
            entity_sampler: nearest_sampler(device, wgpu::AddressMode::ClampToEdge),
            entity_textures: Vec::new(),
            entity_buf,
            weather_pipeline,
            weather_textures: None,
            weather_buf,
            weather_counts: [0; 2],
            entity_draws: Vec::new(),
            uniform,
            bind_group,
            hand_uniform,
            hand_bind_group,
            hand_buf: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("hand vertices"),
                size: 1 << 16,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            hand_draws: Vec::new(),
            offsets_layout,
            offsets,
            offsets_group,
            offset_stride,
            offset_slots,
            sections: HashMap::new(),
            sorted_at: None,
            camera: None,
            columns: HashMap::new(),
            reachable: Vec::new(),
            reachable_for: None,
            // 3 MiB and 4 MiB to start; they grow by half again as the world fills in.
            face_arena: Arena::new(device, "section faces", FACE_BYTES, 1 << 18),
            quad_arena: Arena::new(device, "section quads", QUAD_BYTES, 1 << 16),
            index,
            index_quads,
            depth: None,
            cell_uv: [
                cell_px as f32 / atlas[0].0 as f32,
                cell_px as f32 / atlas[0].1 as f32,
            ],
            atlas_cols: (atlas[0].0 / cell_px) as f32,
            anim_table,
            anim_buf,
            lightmap,
            stats: WorldStats::default(),
        }
    }

    /// Point animated cells at their current frames: `(cell, a | b << 12 | blend << 24)`.
    /// One small buffer write, however many sprites changed.
    pub fn set_animation_frames(&mut self, queue: &wgpu::Queue, frames: &[(u32, u32)]) {
        if frames.is_empty() {
            return;
        }
        for &(cell, packed) in frames {
            if let Some(e) = self.anim_table.get_mut(cell as usize) {
                *e = packed;
            }
        }
        let bytes: Vec<u8> = self
            .anim_table
            .iter()
            .flat_map(|v| v.to_ne_bytes())
            .collect();
        queue.write_buffer(&self.anim_buf, 0, &bytes);
    }

    /// The rain and snow textures (`environment/rain.png`, `snow.png`, RGBA8).
    pub fn set_weather_textures(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rain: (u32, u32, &[u8]),
        snow: (u32, u32, &[u8]),
    ) {
        let sampler = nearest_sampler(device, wgpu::AddressMode::Repeat);
        let group = |img: (u32, u32, &[u8])| {
            let view = crate::gui::create_texture(device, queue, img.0, img.1, img.2)
                .create_view(&Default::default());
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("weather texture"),
                layout: &self.entity_tex_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                ],
            })
        };
        self.weather_textures = Some([group(rain), group(snow)]);
    }

    /// Rain and snow, after the clouds like vanilla.
    pub fn draw_weather<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>) {
        let Some(textures) = &self.weather_textures else {
            return;
        };
        let [rain, snow] = self.weather_counts;
        if rain + snow == 0 {
            return;
        }
        pass.set_pipeline(&self.weather_pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.weather_buf.slice(..));
        if rain > 0 {
            pass.set_bind_group(1, &textures[0], &[]);
            pass.draw(0..rain, 0..1);
        }
        if snow > 0 {
            pass.set_bind_group(1, &textures[1], &[]);
            pass.draw(rain..rain + snow, 0..1);
        }
    }

    /// Upload an entity texture; the id goes in `EntityBatch::texture`.
    pub fn upload_entity_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        w: u32,
        h: u32,
        rgba: &[u8],
    ) -> u32 {
        let tex = crate::gui::create_texture(device, queue, w, h, rgba);
        let view = tex.create_view(&Default::default());
        self.entity_textures
            .push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("entity texture"),
                layout: &self.entity_tex_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.entity_sampler),
                    },
                ],
            }));
        (self.entity_textures.len() - 1) as u32
    }

    fn offsets_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("section offsets"),
            size,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn offsets_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        buf: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("section offsets"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: buf,
                    offset: 0,
                    size: wgpu::BufferSize::new(16),
                }),
            }],
        })
    }

    /// A chunk column was sent for meshing: its sections start out see-through (empty ones
    /// stay that way) until their meshes report otherwise.
    pub fn column_ready(&mut self, cx: i32, cz: i32, min_sy: i32, count: usize) {
        if let std::collections::hash_map::Entry::Vacant(e) = self.columns.entry((cx, cz)) {
            e.insert(crate::occlusion::Column {
                min_sy,
                vis: vec![ALL_VISIBLE; count],
            });
            self.reachable_for = None;
        }
    }

    pub fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, s: &SectionUpload) {
        self.remove_section(s.key);
        if let Some(c) = self.columns.get_mut(&(s.key.0, s.key.2)) {
            if let Some(v) = usize::try_from(s.key.1 - c.min_sy)
                .ok()
                .and_then(|i| c.vis.get_mut(i))
            {
                if *v != s.visibility {
                    *v = s.visibility;
                    self.reachable_for = None;
                }
            }
        }
        let mut g = GpuSection::default();
        for (slot, bytes) in g.faces.iter_mut().zip(s.faces) {
            *slot = self.face_arena.put(device, queue, bytes);
        }
        for (layer, (slot, bytes)) in g.quads.iter_mut().zip(s.quads).enumerate() {
            if layer == 2 && !bytes.is_empty() {
                // Sorted for the current camera when built, like vanilla's compile task.
                let mut t = bytes.to_vec();
                if let Some(cam) = self.camera {
                    sort_translucent(&mut t, section_local(cam, s.key));
                }
                *slot = self.quad_arena.put(device, queue, &t);
                g.translucent = t;
            } else {
                *slot = self.quad_arena.put(device, queue, bytes);
            }
        }
        let max_quads = g.quads.iter().flatten().map(|r| r.1).max().unwrap_or(0);
        if max_quads > self.index_quads {
            (self.index, self.index_quads) = quad_indices(device, max_quads.next_power_of_two());
        }
        if g.faces.iter().chain(&g.quads).any(Option::is_some) {
            self.sections.insert(s.key, g);
        }
    }

    fn free(&mut self, g: GpuSection) {
        for r in g.faces.into_iter().flatten() {
            self.face_arena.free(r);
        }
        for r in g.quads.into_iter().flatten() {
            self.quad_arena.free(r);
        }
    }

    pub fn remove_chunk(&mut self, cx: i32, cz: i32) {
        if self.columns.remove(&(cx, cz)).is_some() {
            self.reachable_for = None;
        }
        let keys: Vec<_> = self
            .sections
            .keys()
            .filter(|k| k.0 == cx && k.2 == cz)
            .copied()
            .collect();
        for k in keys {
            self.remove_section(k);
        }
    }

    /// `LevelRenderer.renderSectionLayer`'s translucency re-sort: once the camera has moved
    /// more than a block, the 15 nearest visible sections with translucent faces are sorted
    /// again (only those sharing an axis with the camera's section unless it changed section).
    fn resort_translucent(
        &mut self,
        queue: &wgpu::Queue,
        camera: [f64; 3],
        visible: &[((i32, i32, i32), [f32; 3], f32)],
    ) {
        let sec = |p: [f64; 3]| {
            (
                (p[0].floor() as i32) >> 4,
                (p[1].floor() as i32) >> 4,
                (p[2].floor() as i32) >> 4,
            )
        };
        if let Some(old) = self.sorted_at {
            let d: f64 = (0..3).map(|i| (camera[i] - old[i]).powi(2)).sum();
            if d <= 1.0 {
                return;
            }
        }
        let cs = sec(camera);
        let changed = self.sorted_at.map_or(true, |o| sec(o) != cs);
        self.sorted_at = Some(camera);
        let mut sorted = 0;
        // Nearest first.
        for (k, _, _) in visible.iter().rev() {
            if sorted >= 15 {
                break;
            }
            if !(changed || k.0 == cs.0 || k.1 == cs.1 || k.2 == cs.2) {
                continue;
            }
            let Some(g) = self.sections.get_mut(k) else {
                continue;
            };
            let Some((start, _)) = g.quads[2] else {
                continue;
            };
            sort_translucent(&mut g.translucent, section_local(camera, *k));
            queue.write_buffer(
                &self.quad_arena.buf,
                start as u64 * QUAD_BYTES,
                &g.translucent,
            );
            sorted += 1;
        }
    }

    pub fn remove_section(&mut self, key: (i32, i32, i32)) {
        if let Some(g) = self.sections.remove(&key) {
            self.free(g);
        }
    }

    pub fn clear(&mut self) {
        self.sections.clear();
        self.sorted_at = None;
        self.columns.clear();
        self.reachable_for = None;
        self.face_arena.list.clear();
        self.quad_arena.list.clear();
    }

    pub fn ensure_depth(&mut self, device: &wgpu::Device, w: u32, h: u32) {
        if !matches!(self.depth, Some((_, dw, dh)) if dw == w && dh == h) {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("depth"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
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

    /// Cull, sort and write per-frame data. Returns the draw order back to front as
    /// (section key, dynamic offset of its camera-relative position).
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        f: &WorldFrame,
        w: u32,
        h: u32,
    ) -> Vec<((i32, i32, i32), u32)> {
        let mut u = Vec::with_capacity(24);
        u.extend(f.view_proj.iter().flatten());
        u.extend([f.fog_color[0], f.fog_color[1], f.fog_color[2], 1.0]);
        u.extend([f.fog_start, f.fog_end, self.cell_uv[0], self.atlas_cols]);
        // Vanilla's outline width: 2.5 px, scaled up past 1920 px wide.
        u.extend([
            w as f32,
            h as f32,
            (w as f32 / 1920.0 * 2.5).max(2.5),
            self.cell_uv[1],
        ]);
        u.extend([if f.fog_cylinder { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0]);
        if let Some(l) = &f.lightmap {
            write_region(queue, &self.lightmap, 0, 0, 0, 16, 16, l);
        }
        queue.write_buffer(&self.uniform, 0, &f32s_to_bytes(&u));

        let planes = frustum_planes(&f.view_proj);
        // Occlusion culling first (vanilla's smart cull), then frustum and fog distance.
        let cam_sec = f.camera.map(|c| (c / 16.0).floor() as i32);
        if self.reachable_for != Some((cam_sec, f.render_distance)) {
            self.reachable = crate::occlusion::visible(&self.columns, f.camera, f.render_distance);
            self.reachable_for = Some((cam_sec, f.render_distance));
        }
        let mut visible: Vec<((i32, i32, i32), [f32; 3], f32)> = self
            .reachable
            .iter()
            .filter(|k| self.sections.contains_key(k))
            .filter_map(|&k| {
                let o = [
                    (k.0 as f64 * 16.0 - f.camera[0]) as f32,
                    (k.1 as f64 * 16.0 - f.camera[1]) as f32,
                    (k.2 as f64 * 16.0 - f.camera[2]) as f32,
                ];
                let c = [o[0] + 8.0, o[1] + 8.0, o[2] + 8.0];
                let dist2 = c[0] * c[0] + c[1] * c[1] + c[2] * c[2];
                // Fog is cylindrical, so the cut is too (half a section diagonal of slack).
                let far = f.fog_end + 14.0;
                if (c[0] * c[0] + c[2] * c[2]).max(c[1] * c[1]) > far * far
                    || !aabb_visible(&planes, o, [o[0] + 16.0, o[1] + 16.0, o[2] + 16.0])
                {
                    return None;
                }
                Some((k, o, dist2))
            })
            .collect();
        // Back to front (translucent needs it; opaque layers draw in reverse).
        visible.sort_by(|a, b| b.2.total_cmp(&a.2));
        self.camera = Some(f.camera);
        self.resort_translucent(queue, f.camera, &visible);
        if visible.len() as u64 > self.offset_slots {
            self.offset_slots = (visible.len() as u64).next_power_of_two();
            self.offsets = Self::offsets_buffer(device, self.offset_stride * self.offset_slots);
            self.offsets_group = Self::offsets_group(device, &self.offsets_layout, &self.offsets);
        }
        if !visible.is_empty() {
            let stride = self.offset_stride as usize;
            let mut data = vec![0u8; visible.len() * stride];
            for (v, slot) in visible.iter().zip(data.chunks_exact_mut(stride)) {
                slot[..12].copy_from_slice(&f32s_to_bytes(&v.1));
            }
            queue.write_buffer(&self.offsets, 0, &data);
        }
        // Outline edges: 12 per box.
        let mut edges: Vec<f32> = Vec::new();
        for b in f.outline.iter().take(16) {
            let c = |i: usize| {
                [
                    if i & 1 != 0 { b[3] } else { b[0] },
                    if i & 2 != 0 { b[4] } else { b[1] },
                    if i & 4 != 0 { b[5] } else { b[2] },
                ]
            };
            for (i, j) in [
                (0, 1),
                (2, 3),
                (4, 5),
                (6, 7),
                (0, 2),
                (1, 3),
                (4, 6),
                (5, 7),
                (0, 4),
                (1, 5),
                (2, 6),
                (3, 7),
            ] {
                edges.extend(c(i));
                edges.extend(c(j));
            }
        }
        self.line_count = (edges.len() / 6) as u32;
        // Weather: rain then snow in one buffer.
        let weather_bytes = f.weather[0].len() + f.weather[1].len();
        if weather_bytes as u64 > self.weather_buf.size() {
            self.weather_buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("weather vertices"),
                size: (weather_bytes as u64).next_power_of_two(),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !f.weather[0].is_empty() {
            queue.write_buffer(&self.weather_buf, 0, &f.weather[0]);
        }
        if !f.weather[1].is_empty() {
            queue.write_buffer(&self.weather_buf, f.weather[0].len() as u64, &f.weather[1]);
        }
        self.weather_counts = [
            (f.weather[0].len() / 28) as u32,
            (f.weather[1].len() / 28) as u32,
        ];
        // Entities: one buffer for the frame, a draw per texture batch.
        let textures = self.entity_textures.len();
        upload_entities(
            device,
            queue,
            &f.entities,
            textures,
            &mut self.entity_buf,
            &mut self.entity_draws,
        );
        upload_entities(
            device,
            queue,
            &f.hand,
            textures,
            &mut self.hand_buf,
            &mut self.hand_draws,
        );
        if !f.hand.is_empty() {
            // Same uniforms with the hand's projection and no fog.
            let mut h = u.clone();
            h[..16].copy_from_slice(&f.hand_proj.concat());
            h[20] = 1.0e9;
            h[21] = 2.0e9;
            queue.write_buffer(&self.hand_uniform, 0, &f32s_to_bytes(&h));
        }
        if !edges.is_empty() {
            queue.write_buffer(&self.line_buf, 0, &f32s_to_bytes(&edges));
        }
        self.stats.sections = self.sections.len();
        self.stats.drawn_sections = visible.len();
        let (fu, fc) = self.face_arena.bytes();
        let (qu, qc) = self.quad_arena.bytes();
        self.stats.gpu_bytes = fu + qu;
        self.stats.gpu_capacity = fc + qc;
        self.stats.drawn_quads = visible
            .iter()
            .filter_map(|v| self.sections.get(&v.0))
            .flat_map(|s| s.faces.iter().chain(&s.quads).flatten())
            .map(|r| r.1 as usize)
            .sum();
        visible
            .iter()
            .enumerate()
            .map(|(i, v)| (v.0, (i as u64 * self.offset_stride) as u32))
            .collect()
    }

    /// The first-person hand, in a pass whose depth was just cleared.
    pub fn draw_hand<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>) {
        if self.hand_draws.is_empty() {
            return;
        }
        pass.set_bind_group(0, &self.hand_bind_group, &[]);
        pass.set_vertex_buffer(0, self.hand_buf.slice(..));
        self.draw_entity_list(pass, &self.hand_draws);
    }

    /// Entity draws in order, switching pipelines by blend mode (0 opaque, 1 alpha, 2 added).
    fn draw_entity_list<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        draws: &[(u32, u32, u32, u8)],
    ) {
        let mut current = None;
        for &(tex, first, n, mode) in draws {
            if current != Some(mode) {
                pass.set_pipeline(match mode {
                    0 => &self.entity_pipeline,
                    1 => &self.entity_blend_pipeline,
                    _ => &self.entity_add_pipeline,
                });
                current = Some(mode);
            }
            pass.set_bind_group(1, &self.entity_textures[tex as usize], &[]);
            pass.draw(first..first + n, 0..1);
        }
    }

    /// Whether `draw_hand` has anything to draw.
    pub fn has_hand(&self) -> bool {
        !self.hand_draws.is_empty()
    }

    pub fn draw<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>, order: &[((i32, i32, i32), u32)]) {
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_index_buffer(self.index.slice(..), wgpu::IndexFormat::Uint32);
        for layer in 0..3 {
            // The block outline goes after the opaque layers and before translucent, like vanilla.
            if layer == 2 && !self.entity_draws.is_empty() {
                pass.set_vertex_buffer(0, self.entity_buf.slice(..));
                self.draw_entity_list(pass, &self.entity_draws);
            }
            if layer == 2 && self.line_count > 0 {
                pass.set_pipeline(&self.line_pipeline);
                pass.set_bind_group(1, &self.offsets_group, &[0]);
                pass.set_vertex_buffer(0, self.line_buf.slice(..));
                pass.draw(0..6, 0..self.line_count);
            }
            // Opaque layers front to back helps early depth rejection; translucent back to front.
            let sections = || -> Box<dyn Iterator<Item = (&GpuSection, u32)>> {
                let it = order
                    .iter()
                    .filter_map(|(k, off)| self.sections.get(k).map(|s| (s, *off)));
                if layer == 2 {
                    Box::new(it)
                } else {
                    Box::new(it.rev())
                }
            };
            if layer < 2 {
                pass.set_pipeline(&self.face_pipelines[layer]);
                pass.set_vertex_buffer(0, self.face_arena.buf.slice(..));
                for (s, off) in sections() {
                    if let Some((start, n)) = s.faces[layer] {
                        pass.set_bind_group(1, &self.offsets_group, &[off]);
                        pass.draw(0..6, start..start + n);
                    }
                }
            }
            pass.set_pipeline(&self.quad_pipelines[layer]);
            pass.set_vertex_buffer(0, self.quad_arena.buf.slice(..));
            for (s, off) in sections() {
                if let Some((start, n)) = s.quads[layer] {
                    pass.set_bind_group(1, &self.offsets_group, &[off]);
                    pass.draw_indexed(0..n * 6, (start * 4) as i32, 0..1);
                }
            }
        }
    }
}

/// The camera in a section's local block coordinates.
fn section_local(camera: [f64; 3], key: (i32, i32, i32)) -> [f32; 3] {
    [
        (camera[0] - key.0 as f64 * 16.0) as f32,
        (camera[1] - key.1 as f64 * 16.0) as f32,
        (camera[2] - key.2 as f64 * 16.0) as f32,
    ]
}

/// `VertexSorting.byDistance`: quads (four 16-byte `QuadVertex`es each, positions stored as
/// `(p + 8) * 256`) ordered farthest first from `cam`, by their centres; ties keep their order.
fn sort_translucent(bytes: &mut [u8], cam: [f32; 3]) {
    let n = bytes.len() / QUAD_BYTES as usize;
    let mut keys: Vec<(f32, usize)> = (0..n)
        .map(|q| {
            let mut c = [0.0f32; 3];
            for v in 0..4 {
                let at = q * 64 + v * 16;
                for (a, c) in c.iter_mut().enumerate() {
                    let raw = u16::from_ne_bytes([bytes[at + a * 2], bytes[at + a * 2 + 1]]);
                    *c += raw as f32 / 256.0 - 8.0;
                }
            }
            let d: f32 = (0..3).map(|a| (c[a] / 4.0 - cam[a]).powi(2)).sum();
            (d, q)
        })
        .collect();
    keys.sort_by(|a, b| b.0.total_cmp(&a.0));
    let src = bytes.to_vec();
    for (j, &(_, q)) in keys.iter().enumerate() {
        bytes[j * 64..(j + 1) * 64].copy_from_slice(&src[q * 64..(q + 1) * 64]);
    }
}

#[allow(clippy::too_many_arguments)]
fn write_region(
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    level: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    rgba: &[u8],
) {
    queue.write_texture(
        wgpu::ImageCopyTexture {
            texture: tex,
            mip_level: level,
            origin: wgpu::Origin3d { x, y, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::ImageDataLayout {
            offset: 0,
            bytes_per_row: Some(4 * w),
            rows_per_image: Some(h),
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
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

/// Upload entity batches into one vertex buffer (grown as needed), opaque batches first, and
/// list their draws as (texture, first vertex, count, blend mode): opaque, then blended in
/// order, then additive.
fn upload_entities(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    batches: &[EntityBatch],
    textures: usize,
    buf: &mut wgpu::Buffer,
    draws: &mut Vec<(u32, u32, u32, u8)>,
) {
    draws.clear();
    let total: usize = batches.iter().map(|b| b.vertices.len()).sum();
    if total as u64 > buf.size() {
        *buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("entity vertices"),
            size: (total as u64).next_power_of_two(),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
    }
    let mut at = 0u64;
    let mode = |b: &EntityBatch| {
        if b.additive {
            2
        } else {
            b.translucent as u8
        }
    };
    for m in 0..3u8 {
        for b in batches
            .iter()
            .filter(|b| mode(b) == m && !b.vertices.is_empty() && (b.texture as usize) < textures)
        {
            queue.write_buffer(buf, at, &b.vertices);
            draws.push((
                b.texture,
                (at / 24) as u32,
                (b.vertices.len() / 24) as u32,
                m,
            ));
            at += b.vertices.len() as u64;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translucent_quads_sort_far_to_near() {
        // Three one-vertex-repeated quads at x = 1, 9 and 5 (section-local); camera at x = 0.
        let quad = |x: f32| {
            let raw = ((x + 8.0) * 256.0) as u16;
            let mut q = Vec::new();
            for _ in 0..4 {
                q.extend(raw.to_ne_bytes());
                q.extend(((8.0 * 256.0) as u16).to_ne_bytes());
                q.extend(((8.0 * 256.0) as u16).to_ne_bytes());
                q.extend([x as u8; 10]);
            }
            q
        };
        let mut b = [quad(1.0), quad(9.0), quad(5.0)].concat();
        sort_translucent(&mut b, [0.0, 0.0, 0.0]);
        let order: Vec<u8> = (0..3).map(|q| b[q * 64 + 6]).collect();
        assert_eq!(order, [9, 5, 1]);
    }

    #[test]
    fn frustum_culls_behind_camera() {
        // Identity-ish perspective looking down -Z (column-major).
        let f = 1.0 / (35f32.to_radians()).tan();
        let (near, far) = (0.05f32, 500.0f32);
        let m = [
            [f, 0.0, 0.0, 0.0],
            [0.0, f, 0.0, 0.0],
            [0.0, 0.0, far / (near - far), -1.0],
            [0.0, 0.0, near * far / (near - far), 0.0],
        ];
        let p = frustum_planes(&m);
        assert!(
            aabb_visible(&p, [-1.0, -1.0, -20.0], [1.0, 1.0, -18.0]),
            "in front"
        );
        assert!(
            !aabb_visible(&p, [-1.0, -1.0, 18.0], [1.0, 1.0, 20.0]),
            "behind"
        );
        assert!(
            !aabb_visible(&p, [200.0, -1.0, -20.0], [210.0, 1.0, -18.0]),
            "far right"
        );
        assert!(
            aabb_visible(&p, [-8.0, -8.0, -8.0], [8.0, 8.0, 8.0]),
            "around the camera"
        );
    }

    #[test]
    fn free_list_reuses_and_coalesces() {
        let mut l = FreeList::new(100);
        let a = l.alloc(30).unwrap();
        let b = l.alloc(30).unwrap();
        let c = l.alloc(30).unwrap();
        assert_eq!((a, b, c), (0, 30, 60));
        assert_eq!(l.alloc(20), None, "only 10 left");
        l.free(b, 30);
        assert_eq!(l.alloc(20), Some(30), "first fit reuses the hole");
        l.free(30, 20);
        l.free(a, 30);
        l.free(c, 30);
        assert_eq!(
            l.free,
            vec![(0, 100)],
            "neighbours merge back into one range"
        );
        assert_eq!(l.used, 0);
        l.alloc(100).unwrap();
        l.grow(250);
        assert_eq!(l.alloc(150), Some(100));
        assert_eq!(l.used, 250);
    }
}
