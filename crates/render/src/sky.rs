//! The overworld sky as vanilla's `LevelRenderer.renderSky` draws it: a disc 16 blocks above
//! the camera in the sky colour, fogged towards the horizon; the sunrise glow; the sun and the
//! moon (by phase) on the celestial sphere, added on top; stars; and a black disc below when
//! the camera is under the horizon.

use crate::gui::f32s_to_bytes;

/// Per-frame sky state (`ClientLevel.getSkyColor`, `getSunriseColor`, `getTimeOfDay`, ...).
#[derive(Clone, Debug)]
pub struct SkyFrame {
    pub sky_color: [f32; 3],
    /// Sunrise/sunset glow (RGBA), if any.
    pub sunrise: Option<[f32; 4]>,
    /// `getTimeOfDay`, 0 at noon.
    pub time_of_day: f32,
    /// 0..7.
    pub moon_phase: u32,
    pub star_brightness: f32,
    /// `getRainLevel`: hides the sun, moon and stars.
    pub rain: f32,
    /// The camera is below the horizon height (draw the dark disc).
    pub below_horizon: bool,
    /// The End's sky box instead of all of the above (`renderEndSky`).
    pub end: bool,
}

const SHADER: &str = r#"
struct U {
    view_proj: mat4x4<f32>,
    // Ry(-90) * Rx(time of day * 360): the sun, moon and stars.
    celestial: mat4x4<f32>,
    // Rx(90) * Rz(0 or 180) * Rz(90): the sunrise fan.
    sunrise_m: mat4x4<f32>,
    sky_color: vec4<f32>,
    fog_color: vec4<f32>,
    sunrise: vec4<f32>,
    // fog end, star brightness, 1 - rain, fog start
    params: vec4<f32>,
    // moon phase UVs: u0, v0, u1, v1
    moon: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var sun_tex: texture_2d<f32>;
@group(0) @binding(2) var moon_tex: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;
@group(0) @binding(4) var end_tex: texture_2d<f32>;
@group(0) @binding(5) var end_samp: sampler;

struct VO {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) dist: f32,
};

fn clip(p: vec3<f32>) -> vec4<f32> {
    return u.view_proj * vec4<f32>(p, 1.0);
}

// linear_fog, cylindrical, with FogMode.FOG_SKY distances (0 to the render distance in air,
// the fluid's fog when the camera is in one).
fn sky_fog(c: vec3<f32>, dist: f32) -> vec3<f32> {
    if (dist <= u.params.w) {
        return c;
    }
    let f = select(1.0, smoothstep(u.params.w, u.params.x, dist), dist < u.params.x);
    return mix(c, u.fog_color.rgb, f);
}

// buildSkyDisc: a fan of 9 rim points around the centre at height y, as a triangle list.
fn disc(vi: u32, y: f32) -> vec3<f32> {
    let tri = vi / 3u;
    let k = vi % 3u;
    if (k == 0u) {
        return vec3<f32>(0.0, y, 0.0);
    }
    let i = f32(i32(tri + k - 1u) * 45 - 180) * 0.017453292;
    return vec3<f32>(sign(y) * 512.0 * cos(i), y, 512.0 * sin(i));
}

@vertex
fn vs_disc(@builtin(vertex_index) vi: u32) -> VO {
    let p = disc(vi, 16.0);
    var o: VO;
    o.pos = clip(p);
    o.color = vec4<f32>(u.sky_color.rgb, 1.0);
    o.dist = max(length(p.xz), abs(p.y));
    return o;
}

// The dark disc 16 below, moved up by 12, in black.
@vertex
fn vs_dark(@builtin(vertex_index) vi: u32) -> VO {
    let p = disc(vi, -16.0) + vec3<f32>(0.0, 12.0, 0.0);
    var o: VO;
    o.pos = clip(p);
    o.color = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    o.dist = max(length(p.xz), abs(p.y));
    return o;
}

@fragment
fn fs_fogged(i: VO) -> @location(0) vec4<f32> {
    return vec4<f32>(sky_fog(i.color.rgb, i.dist), 1.0);
}

// The sunrise fan: centre (0, 100, 0) in the glow colour, 17 rim points fading out.
@vertex
fn vs_sunrise(@builtin(vertex_index) vi: u32) -> VO {
    let tri = vi / 3u;
    let k = vi % 3u;
    var p = vec3<f32>(0.0, 100.0, 0.0);
    var c = u.sunrise;
    if (k != 0u) {
        let o = f32(tri + k - 1u) * 6.2831855 / 16.0;
        p = vec3<f32>(sin(o) * 120.0, cos(o) * 120.0, -cos(o) * 40.0 * u.sunrise.a);
        c = vec4<f32>(u.sunrise.rgb, 0.0);
    }
    var o: VO;
    o.pos = clip((u.sunrise_m * vec4<f32>(p, 1.0)).xyz);
    o.color = c;
    return o;
}

@fragment
fn fs_color(i: VO) -> @location(0) vec4<f32> {
    return i.color;
}

// Sun (30 wide, at +100) and moon (20 wide, at -100) quads on the celestial sphere.
fn body(vi: u32, k: f32, y: f32) -> vec3<f32> {
    let corner = (0x320210u >> (vi * 4u)) & 15u;
    var xs = array<f32, 4>(-1.0, 1.0, 1.0, -1.0);
    var zs = array<f32, 4>(-1.0, -1.0, 1.0, 1.0);
    var z = zs[corner];
    if (y < 0.0) {
        z = -z;
    }
    return (u.celestial * vec4<f32>(xs[corner] * k, y, z * k, 1.0)).xyz;
}

@vertex
fn vs_sun(@builtin(vertex_index) vi: u32) -> VO {
    let corner = (0x320210u >> (vi * 4u)) & 15u;
    var us = array<f32, 4>(0.0, 1.0, 1.0, 0.0);
    var vs = array<f32, 4>(0.0, 0.0, 1.0, 1.0);
    var o: VO;
    o.pos = clip(body(vi, 30.0, 100.0));
    o.uv = vec2<f32>(us[corner], vs[corner]);
    o.color = vec4<f32>(1.0, 1.0, 1.0, u.params.z);
    return o;
}

@vertex
fn vs_moon(@builtin(vertex_index) vi: u32) -> VO {
    let corner = (0x320210u >> (vi * 4u)) & 15u;
    // (p, q), (t, q), (t, o), (p, o): u1 v1, u0 v1, u0 v0, u1 v0.
    var us = array<f32, 4>(u.moon.z, u.moon.x, u.moon.x, u.moon.z);
    var vs = array<f32, 4>(u.moon.w, u.moon.w, u.moon.y, u.moon.y);
    var o: VO;
    o.pos = clip(body(vi, 20.0, -100.0));
    o.uv = vec2<f32>(us[corner], vs[corner]);
    o.color = vec4<f32>(1.0, 1.0, 1.0, u.params.z);
    return o;
}

@fragment
fn fs_sun(i: VO) -> @location(0) vec4<f32> {
    return textureSample(sun_tex, samp, i.uv) * i.color;
}

@fragment
fn fs_moon(i: VO) -> @location(0) vec4<f32> {
    return textureSample(moon_tex, samp, i.uv) * i.color;
}

// LevelRenderer.renderEndSky: six faces of a 200-block box, each the bottom face turned
// into place, with the texture repeated 16 times, tinted (40, 40, 40).
@vertex
fn vs_end(@builtin(vertex_index) vi: u32) -> VO {
    let face = vi / 6u;
    let corner = (0x320210u >> ((vi % 6u) * 4u)) & 15u;
    var xs = array<f32, 4>(-100.0, -100.0, 100.0, 100.0);
    var zs = array<f32, 4>(-100.0, 100.0, 100.0, -100.0);
    var us = array<f32, 4>(0.0, 0.0, 16.0, 16.0);
    var vs = array<f32, 4>(0.0, 16.0, 16.0, 0.0);
    var p = vec3<f32>(xs[corner], -100.0, zs[corner]);
    // Axis.XP / Axis.ZP rotations of 90, -90 and 180 degrees.
    if (face == 1u) {
        p = vec3<f32>(p.x, -p.z, p.y);
    } else if (face == 2u) {
        p = vec3<f32>(p.x, p.z, -p.y);
    } else if (face == 3u) {
        p = vec3<f32>(p.x, -p.y, -p.z);
    } else if (face == 4u) {
        p = vec3<f32>(-p.y, p.x, p.z);
    } else if (face == 5u) {
        p = vec3<f32>(p.y, -p.x, p.z);
    }
    var o: VO;
    o.pos = clip(p);
    o.uv = vec2<f32>(us[corner], vs[corner]);
    o.color = vec4<f32>(vec3<f32>(40.0 / 255.0), 1.0);
    return o;
}

@fragment
fn fs_end(i: VO) -> @location(0) vec4<f32> {
    return textureSample(end_tex, end_samp, i.uv) * i.color;
}

// Stars: a static buffer of quads, coloured (b, b, b, b) for star brightness b.
@vertex
fn vs_stars(@location(0) p: vec3<f32>) -> VO {
    var o: VO;
    o.pos = clip((u.celestial * vec4<f32>(p, 1.0)).xyz);
    let b = u.params.y;
    o.color = vec4<f32>(b, b, b, b);
    return o;
}
"#;

/// `LegacyRandomSource` for the star field.
struct JavaRandom(i64);

impl JavaRandom {
    fn new(seed: i64) -> JavaRandom {
        JavaRandom((seed ^ 0x5DEECE66D) & ((1 << 48) - 1))
    }

    fn next(&mut self, bits: u32) -> i32 {
        self.0 = self.0.wrapping_mul(0x5DEECE66D).wrapping_add(11) & ((1 << 48) - 1);
        (self.0 >> (48 - bits)) as i32
    }

    fn next_float(&mut self) -> f32 {
        self.next(24) as f32 / (1 << 24) as f32
    }

    fn next_double(&mut self) -> f64 {
        (((self.next(26) as i64) << 27) + self.next(27) as i64) as f64 * (1.0 / (1u64 << 53) as f64)
    }
}

/// `LevelRenderer.drawStars`: 1500 random quads on a sphere of radius 100, as triangles.
pub fn star_vertices() -> Vec<[f32; 3]> {
    let mut r = JavaRandom::new(10842);
    let mut out = Vec::new();
    for _ in 0..1500 {
        let mut d = (r.next_float() * 2.0 - 1.0) as f64;
        let mut e = (r.next_float() * 2.0 - 1.0) as f64;
        let mut f = (r.next_float() * 2.0 - 1.0) as f64;
        let g = (0.15f32 + r.next_float() * 0.1) as f64;
        let mut h = d * d + e * e + f * f;
        if h < 1.0 && h > 0.01 {
            h = 1.0 / h.sqrt();
            d *= h;
            e *= h;
            f *= h;
            let (j, k, l) = (d * 100.0, e * 100.0, f * 100.0);
            let m = d.atan2(f);
            let (n, o) = (m.sin(), m.cos());
            let p = (d * d + f * f).sqrt().atan2(e);
            let (q, rr) = (p.sin(), p.cos());
            let s = r.next_double() * std::f64::consts::PI * 2.0;
            let (t, uu) = (s.sin(), s.cos());
            let quad: [[f32; 3]; 4] = std::array::from_fn(|v| {
                let v = v as i32;
                let x = ((v & 2) - 1) as f64 * g;
                let y = (((v + 1) & 2) - 1) as f64 * g;
                let aa = x * uu - y * t;
                let ab = y * uu + x * t;
                let ad = aa * q + 0.0 * rr;
                let ae = 0.0 * q - aa * rr;
                let af = ae * n - ab * o;
                let ah = ab * n + ae * o;
                [(j + af) as f32, (k + ad) as f32, (l + ah) as f32]
            });
            out.extend([quad[0], quad[1], quad[2], quad[2], quad[3], quad[0]]);
        }
    }
    out
}

type M4 = [[f32; 4]; 4];

fn mul(a: &M4, b: &M4) -> M4 {
    let mut o = [[0.0; 4]; 4];
    for (c, col) in o.iter_mut().enumerate() {
        for (r, v) in col.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[k][r] * b[c][k]).sum();
        }
    }
    o
}

/// Column-major rotations about the axes (degrees, counter-clockwise looking down the axis).
fn rot(axis: usize, deg: f32) -> M4 {
    let (s, c) = deg.to_radians().sin_cos();
    match axis {
        0 => [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, c, s, 0.0],
            [0.0, -s, c, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        1 => [
            [c, 0.0, -s, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [s, 0.0, c, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        _ => [
            [c, s, 0.0, 0.0],
            [-s, c, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    }
}

pub(crate) struct SkyRenderer {
    disc: wgpu::RenderPipeline,
    dark: wgpu::RenderPipeline,
    sunrise: wgpu::RenderPipeline,
    sun: wgpu::RenderPipeline,
    moon: wgpu::RenderPipeline,
    stars: wgpu::RenderPipeline,
    end: wgpu::RenderPipeline,
    star_buf: wgpu::Buffer,
    star_count: u32,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    frame: Option<SkyFrame>,
}

impl SkyRenderer {
    /// `sun` and `moon` are `environment/sun.png` and `environment/moon_phases.png` (RGBA).
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        depth: wgpu::TextureFormat,
        sun: (u32, u32, &[u8]),
        moon: (u32, u32, &[u8]),
        end: (u32, u32, &[u8]),
    ) -> SkyRenderer {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sky"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sky"),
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
                tex_entry(1),
                tex_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                tex_entry(4),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sky uniform"),
            size: 64 * 3 + 16 * 5,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sun_view = crate::gui::create_texture(device, queue, sun.0, sun.1, sun.2)
            .create_view(&Default::default());
        let moon_view = crate::gui::create_texture(device, queue, moon.0, moon.1, moon.2)
            .create_view(&Default::default());
        let sampler = crate::gui::nearest_sampler(device, wgpu::AddressMode::ClampToEdge);
        let end_view = crate::gui::create_texture(device, queue, end.0, end.1, end.2)
            .create_view(&Default::default());
        let end_sampler = crate::gui::nearest_sampler(device, wgpu::AddressMode::Repeat);
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sky"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&sun_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&moon_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&end_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(&end_sampler),
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sky"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let additive = wgpu::BlendState {
            // blendFuncSeparate(SRC_ALPHA, ONE, ONE, ZERO)
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::Zero,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let star_layout = [wgpu::VertexBufferLayout {
            array_stride: 12,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3],
        }];
        let make = |vs: &str,
                    fs: &str,
                    blend: Option<wgpu::BlendState>,
                    buffers: &[wgpu::VertexBufferLayout]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(vs),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState::default(),
                // The sky never writes depth and is drawn first.
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: depth,
                    depth_write_enabled: false,
                    depth_compare: wgpu::CompareFunction::Always,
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
        let stars = star_vertices();
        let star_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("stars"),
            size: (stars.len() * 12) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&star_buf, 0, &f32s_to_bytes(&stars.concat()));
        SkyRenderer {
            disc: make("vs_disc", "fs_fogged", None, &[]),
            dark: make("vs_dark", "fs_fogged", None, &[]),
            sunrise: make(
                "vs_sunrise",
                "fs_color",
                Some(wgpu::BlendState::ALPHA_BLENDING),
                &[],
            ),
            sun: make("vs_sun", "fs_sun", Some(additive), &[]),
            moon: make("vs_moon", "fs_moon", Some(additive), &[]),
            stars: make("vs_stars", "fs_color", Some(additive), &star_layout),
            end: make(
                "vs_end",
                "fs_end",
                Some(wgpu::BlendState::ALPHA_BLENDING),
                &[],
            ),
            star_buf,
            star_count: stars.len() as u32,
            uniform,
            bind_group,
            frame: None,
        }
    }

    pub fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        view_proj: &M4,
        fog_color: [f32; 3],
        fog: [f32; 2],
        sky: Option<&SkyFrame>,
    ) {
        self.frame = sky.cloned();
        let Some(s) = sky else { return };
        let celestial = mul(&rot(1, -90.0), &rot(0, s.time_of_day * 360.0));
        let flip = if (s.time_of_day * std::f32::consts::TAU).sin() < 0.0 {
            180.0
        } else {
            0.0
        };
        let sunrise_m = mul(&mul(&rot(0, 90.0), &rot(2, flip)), &rot(2, 90.0));
        let (col, row) = ((s.moon_phase % 4) as f32, (s.moon_phase / 4 % 2) as f32);
        let mut u = Vec::with_capacity(68);
        u.extend(view_proj.iter().flatten());
        u.extend(celestial.iter().flatten());
        u.extend(sunrise_m.iter().flatten());
        u.extend([s.sky_color[0], s.sky_color[1], s.sky_color[2], 1.0]);
        u.extend([fog_color[0], fog_color[1], fog_color[2], 1.0]);
        u.extend(s.sunrise.unwrap_or([0.0; 4]));
        let clear = 1.0 - s.rain;
        u.extend([fog[1], s.star_brightness * clear, clear, fog[0]]);
        u.extend([col / 4.0, row / 2.0, (col + 1.0) / 4.0, (row + 1.0) / 2.0]);
        queue.write_buffer(&self.uniform, 0, &f32s_to_bytes(&u));
    }

    pub fn draw<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>) {
        let Some(s) = &self.frame else { return };
        pass.set_bind_group(0, &self.bind_group, &[]);
        if s.end {
            pass.set_pipeline(&self.end);
            pass.draw(0..36, 0..1);
            return;
        }
        pass.set_pipeline(&self.disc);
        pass.draw(0..24, 0..1);
        if s.sunrise.is_some() {
            pass.set_pipeline(&self.sunrise);
            pass.draw(0..48, 0..1);
        }
        if s.rain < 1.0 {
            pass.set_pipeline(&self.sun);
            pass.draw(0..6, 0..1);
            pass.set_pipeline(&self.moon);
            pass.draw(0..6, 0..1);
            if s.star_brightness * (1.0 - s.rain) > 0.0 {
                pass.set_pipeline(&self.stars);
                pass.set_vertex_buffer(0, self.star_buf.slice(..));
                pass.draw(0..self.star_count, 0..1);
            }
        }
        if s.below_horizon {
            pass.set_pipeline(&self.dark);
            pass.draw(0..24, 0..1);
        }
    }
}

/// Per-frame cloud state (`LevelRenderer.renderClouds`).
#[derive(Clone, Copy, Debug)]
pub struct CloudFrame {
    pub camera: [f64; 3],
    /// `LevelRenderer.ticks` plus the partial tick.
    pub ticks: f32,
    /// `DimensionSpecialEffects.getCloudHeight` (192 in the overworld).
    pub height: f32,
    /// `ClientLevel.getCloudColor`.
    pub color: [f32; 3],
}

const CLOUD_SHADER: &str = r#"
struct U {
    view_proj: mat4x4<f32>,
    // xyz: translation after scaling the cloud grid by (12, 1, 12); w unused
    offset: vec4<f32>,
    fog_color: vec4<f32>,
    // fog start, fog end
    fog: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var tex: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

struct VO {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) dist: f32,
};

@vertex
fn vs(@location(0) p: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) c: vec4<f32>) -> VO {
    let world = vec3<f32>(p.x * 12.0, p.y, p.z * 12.0) + u.offset.xyz;
    var o: VO;
    o.pos = u.view_proj * vec4<f32>(world, 1.0);
    o.uv = uv;
    o.color = c;
    o.dist = max(length(world.xz), abs(world.y));
    return o;
}

// position_tex_color_normal: alpha-tested below 0.1, then terrain fog.
@fragment
fn fs(i: VO) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, i.uv) * i.color;
    if (c.a < 0.1) {
        discard;
    }
    var rgb = c.rgb;
    if (i.dist > u.fog.x) {
        let f = select(1.0, smoothstep(u.fog.x, u.fog.y, i.dist), i.dist < u.fog.y);
        rgb = mix(rgb, u.fog_color.rgb, f);
    }
    return vec4<f32>(rgb, c.a);
}
"#;

/// `LevelRenderer.buildClouds` (fancy): 8x8 groups of 8x8 cells around the camera cell, with
/// tops, bottoms and shaded sides. Each vertex is position, UV and RGBA (9 floats).
pub fn build_clouds(x: f64, y: f64, z: f64, color: [f32; 3]) -> Vec<[f32; 9]> {
    const G: f32 = 0.00390625;
    const H: f32 = 9.765625E-4;
    let k = x.floor() as f32 * G;
    let l = z.floor() as f32 * G;
    let [m, n, o] = color;
    let side_x = [m * 0.9, n * 0.9, o * 0.9];
    let bottom = [m * 0.7, n * 0.7, o * 0.7];
    let side_z = [m * 0.8, n * 0.8, o * 0.8];
    let ab = (y / 4.0).floor() as f32 * 4.0;
    let mut out = Vec::new();
    let mut quad = |v: [[f32; 5]; 4], c: [f32; 3]| {
        let vert = |i: usize| {
            [
                v[i][0], v[i][1], v[i][2], v[i][3], v[i][4], c[0], c[1], c[2], 0.8,
            ]
        };
        out.extend([vert(0), vert(1), vert(2), vert(2), vert(3), vert(0)]);
    };
    for ac in -3..=4 {
        for ad in -3..=4 {
            let ae = (ac * 8) as f32;
            let af = (ad * 8) as f32;
            let uv = |u: f32, v: f32| [u * G + k, v * G + l];
            let p = |px: f32, py: f32, pz: f32, u: [f32; 2]| [px, py, pz, u[0], u[1]];
            if ab > -5.0 {
                quad(
                    [
                        p(ae, ab, af + 8.0, uv(ae, af + 8.0)),
                        p(ae + 8.0, ab, af + 8.0, uv(ae + 8.0, af + 8.0)),
                        p(ae + 8.0, ab, af, uv(ae + 8.0, af)),
                        p(ae, ab, af, uv(ae, af)),
                    ],
                    bottom,
                );
            }
            if ab <= 5.0 {
                let t = ab + 4.0 - H;
                quad(
                    [
                        p(ae, t, af + 8.0, uv(ae, af + 8.0)),
                        p(ae + 8.0, t, af + 8.0, uv(ae + 8.0, af + 8.0)),
                        p(ae + 8.0, t, af, uv(ae + 8.0, af)),
                        p(ae, t, af, uv(ae, af)),
                    ],
                    color,
                );
            }
            if ac > -1 {
                for ag in 0..8 {
                    let x0 = ae + ag as f32;
                    let u = x0 + 0.5;
                    quad(
                        [
                            p(x0, ab, af + 8.0, uv(u, af + 8.0)),
                            p(x0, ab + 4.0, af + 8.0, uv(u, af + 8.0)),
                            p(x0, ab + 4.0, af, uv(u, af)),
                            p(x0, ab, af, uv(u, af)),
                        ],
                        side_x,
                    );
                }
            }
            if ac <= 1 {
                for ag in 0..8 {
                    let x0 = ae + ag as f32 + 1.0 - H;
                    let u = ae + ag as f32 + 0.5;
                    quad(
                        [
                            p(x0, ab, af + 8.0, uv(u, af + 8.0)),
                            p(x0, ab + 4.0, af + 8.0, uv(u, af + 8.0)),
                            p(x0, ab + 4.0, af, uv(u, af)),
                            p(x0, ab, af, uv(u, af)),
                        ],
                        side_x,
                    );
                }
            }
            if ad > -1 {
                for ag in 0..8 {
                    let z0 = af + ag as f32;
                    let v = z0 + 0.5;
                    quad(
                        [
                            p(ae, ab + 4.0, z0, uv(ae, v)),
                            p(ae + 8.0, ab + 4.0, z0, uv(ae + 8.0, v)),
                            p(ae + 8.0, ab, z0, uv(ae + 8.0, v)),
                            p(ae, ab, z0, uv(ae, v)),
                        ],
                        side_z,
                    );
                }
            }
            if ad <= 1 {
                for ag in 0..8 {
                    let z0 = af + ag as f32 + 1.0 - H;
                    let v = af + ag as f32 + 0.5;
                    quad(
                        [
                            p(ae, ab + 4.0, z0, uv(ae, v)),
                            p(ae + 8.0, ab + 4.0, z0, uv(ae + 8.0, v)),
                            p(ae + 8.0, ab, z0, uv(ae + 8.0, v)),
                            p(ae, ab, z0, uv(ae, v)),
                        ],
                        side_z,
                    );
                }
            }
        }
    }
    out
}

pub(crate) struct CloudRenderer {
    depth_pass: wgpu::RenderPipeline,
    color_pass: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    buf: Option<wgpu::Buffer>,
    count: u32,
    /// The cell and colour the buffer was built for (`prevCloudX/Y/Z`, `prevCloudColor`).
    built: Option<([i32; 3], [f32; 3])>,
    visible: bool,
}

impl CloudRenderer {
    /// `clouds` is `environment/clouds.png` (RGBA8).
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        depth: wgpu::TextureFormat,
        clouds: (u32, u32, &[u8]),
    ) -> CloudRenderer {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("clouds"),
            source: wgpu::ShaderSource::Wgsl(CLOUD_SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("clouds"),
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
            ],
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cloud uniform"),
            size: 64 + 16 * 3,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let view = crate::gui::create_texture(device, queue, clouds.0, clouds.1, clouds.2)
            .create_view(&Default::default());
        let sampler = crate::gui::nearest_sampler(device, wgpu::AddressMode::Repeat);
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("clouds"),
            layout: &layout,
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
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("clouds"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let buffers = [wgpu::VertexBufferLayout {
            array_stride: 36,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x4],
        }];
        // Fancy clouds draw twice: depth only, then colour where the depth matches, so only the
        // nearest cloud surface shows through the blending.
        let make = |write_mask| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("clouds"),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &buffers,
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: depth,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask,
                    })],
                }),
                multiview: None,
                cache: None,
            })
        };
        CloudRenderer {
            depth_pass: make(wgpu::ColorWrites::empty()),
            color_pass: make(wgpu::ColorWrites::ALL),
            uniform,
            bind_group,
            buf: None,
            count: 0,
            built: None,
            visible: false,
        }
    }

    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view_proj: &M4,
        fog_color: [f32; 3],
        fog: [f32; 2],
        c: Option<&CloudFrame>,
    ) {
        self.visible = c.is_some();
        let Some(c) = c else { return };
        let e = (c.ticks * 0.03) as f64;
        let mut i = (c.camera[0] + e) / 12.0;
        let j = (c.height - c.camera[1] as f32 + 0.33) as f64;
        let mut k = c.camera[2] / 12.0 + 0.33000001311302185;
        i -= (i / 2048.0).floor() * 2048.0;
        k -= (k / 2048.0).floor() * 2048.0;
        let l = (i - i.floor()) as f32;
        let m = (j / 4.0 - (j / 4.0).floor()) as f32 * 4.0;
        let n = (k - k.floor()) as f32;
        let cell = [i.floor() as i32, (j / 4.0).floor() as i32, k.floor() as i32];
        let dist2 =
            |a: [f32; 3], b: [f32; 3]| (0..3).map(|q| ((a[q] - b[q]) as f64).powi(2)).sum::<f64>();
        let stale = match self.built {
            Some((cell0, color0)) => cell0 != cell || dist2(color0, c.color) > 2.0e-4,
            None => true,
        };
        if stale {
            let v = build_clouds(i, j, k, c.color);
            let bytes: Vec<u8> = v.iter().flatten().flat_map(|f| f.to_ne_bytes()).collect();
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("clouds"),
                size: bytes.len() as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&buf, 0, &bytes);
            self.buf = Some(buf);
            self.count = v.len() as u32;
            self.built = Some((cell, c.color));
        }
        let mut u = Vec::with_capacity(28);
        u.extend(view_proj.iter().flatten());
        u.extend([-l * 12.0, m, -n * 12.0, 0.0]);
        u.extend([fog_color[0], fog_color[1], fog_color[2], 1.0]);
        u.extend([fog[0], fog[1], 0.0, 0.0]);
        queue.write_buffer(&self.uniform, 0, &f32s_to_bytes(&u));
    }

    pub fn draw<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>) {
        let (true, Some(buf)) = (self.visible, &self.buf) else {
            return;
        };
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, buf.slice(..));
        pass.set_pipeline(&self.depth_pass);
        pass.draw(0..self.count, 0..1);
        pass.set_pipeline(&self.color_pass);
        pass.draw(0..self.count, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stars_lie_on_the_sphere() {
        let v = star_vertices();
        // About half of the 1500 random points fall inside the sphere and become stars.
        assert_eq!(v.len(), 780 * 6);
        for p in v.iter().step_by(7) {
            let r = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
            assert!((r - 100.0).abs() < 0.5, "{r}");
        }
    }

    #[test]
    fn java_random_matches_known_values() {
        // new Random(42).nextFloat() == 0.7275637f
        assert_eq!(JavaRandom::new(42).next_float(), 0.7275637);
    }

    #[test]
    fn celestial_rotation_puts_the_sun_overhead_at_noon() {
        let m = mul(&rot(1, -90.0), &rot(0, 0.0));
        let p = [m[1][0] * 100.0, m[1][1] * 100.0, m[1][2] * 100.0];
        assert!((p[1] - 100.0).abs() < 1e-3, "{p:?}");
        // A quarter turn later (sunset) the sun is on the western horizon.
        let m = mul(&rot(1, -90.0), &rot(0, 90.0));
        let p = [m[1][0] * 100.0, m[1][1] * 100.0, m[1][2] * 100.0];
        assert!(p[1].abs() < 1e-3 && p[0] < -99.0, "{p:?}");
    }
}
