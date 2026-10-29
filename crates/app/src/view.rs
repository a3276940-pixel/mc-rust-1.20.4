//! Bridges the world state to the GPU: schedules section meshing on worker threads, uploads
//! results, frees unloaded chunks, and builds the camera for each frame.

use mc_assets::Assets;
use mc_mesh::atlas::Animations;
use mc_mesh::mesher::MeshEnv;
use mc_mesh::{BlockModels, FaceQuad, MeshJob, MeshWorkers, QuadVertex};
use mc_platform::{Level, Platform};
use mc_render::{Renderer, SectionUpload, WorldFrame};
use mc_world::{RegistryInfo, World};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

/// Sections submitted per frame. Submitting is cheap (workers gather the neighbourhoods);
/// this mostly keeps the job queue from running far ahead of the camera moving.
const SUBMIT_BUDGET: usize = 384;

#[derive(Clone, Copy, Debug, Default)]
pub struct MeshStats {
    pub meshed: u64,
    pub mesh_time: Duration,
    pub in_flight: usize,
    pub pending_chunks: usize,
}

pub struct WorldView {
    pub models: Arc<BlockModels>,
    workers: MeshWorkers,
    generation: u64,
    pending: HashSet<(i32, i32)>,
    /// Columns meshed at least once (later edits remesh single sections).
    meshed: HashSet<(i32, i32)>,
    env: Arc<MeshEnv>,
    animations: Animations,
    pub stats: MeshStats,
}

/// Mesh data types that are #[repr(C)] with no padding bytes.
trait Plain: Copy {}
impl Plain for FaceQuad {}
impl Plain for QuadVertex {}

/// Raw bytes of mesh data for upload.
fn as_bytes<T: Plain>(v: &[T]) -> &[u8] {
    // SAFETY: Plain types are #[repr(C)] with no padding, so every byte is initialised.
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

impl WorldView {
    pub fn new(assets: &Assets, renderer: &mut Renderer, platform: &dyn Platform) -> WorldView {
        let mut models = BlockModels::load(assets);
        let animations = models.atlas.take_animations();
        let s = &models.stats;
        platform.log(
            Level::Info,
            &format!(
                "block models: {} states, {} quads, {} sprites ({} animated) in {:?} (missing: {} models, {} textures)",
                s.states,
                s.quads,
                s.sprites,
                animations.len(),
                s.load_time,
                s.missing_models,
                s.missing_textures
            ),
        );
        let levels: Vec<(u32, u32, &[u8])> = models
            .atlas
            .levels
            .iter()
            .map(|l| (l.width, l.height, l.rgba.as_slice()))
            .collect();
        renderer.init_world(&levels, mc_mesh::atlas::CELL);
        let models = Arc::new(models);
        let threads = std::thread::available_parallelism()
            .map_or(2, |n| n.get().saturating_sub(1))
            .clamp(1, 4);
        let workers = MeshWorkers::new(models.clone(), threads);
        WorldView {
            models,
            workers,
            generation: 0,
            pending: HashSet::new(),
            meshed: HashSet::new(),
            env: Arc::new(MeshEnv::default()),
            animations,
            stats: MeshStats::default(),
        }
    }

    /// Step animated textures by `ticks` client ticks and tell the renderer which frame each
    /// changed sprite shows now.
    pub fn tick_animations(&mut self, renderer: &mut Renderer, ticks: u32) {
        let mut frames: Vec<(u32, u32)> = Vec::new();
        for _ in 0..ticks {
            for f in self.animations.tick() {
                match frames.iter_mut().find(|e| e.0 == f.cell) {
                    Some(e) => e.1 = f.packed(),
                    None => frames.push((f.cell, f.packed())),
                }
            }
        }
        renderer.set_animation_frames(&frames);
    }

    /// The hashed seed from Login/Respawn, for the biome zoom.
    pub fn set_seed(&mut self, seed: i64) {
        Arc::make_mut(&mut self.env).zoom_seed = seed;
    }

    /// Dimension effects that change meshing (the Nether's even face shading).
    pub fn set_dimension(&mut self, constant_ambient: bool) {
        Arc::make_mut(&mut self.env).constant_ambient = constant_ambient;
    }

    /// New world (join, respawn, dimension change, disconnect): drop all meshes.
    pub fn reset(&mut self, renderer: &mut Renderer) {
        self.generation += 1;
        self.pending.clear();
        self.meshed.clear();
        self.stats.in_flight = 0;
        renderer.clear_world();
    }

    pub fn set_registry(&mut self, registry: &RegistryInfo) {
        if !registry.biome_climate.is_empty() {
            let env = Arc::make_mut(&mut self.env);
            env.colors = self.models.biome_colors(&registry.biome_climate);
            env.plains = registry
                .biomes
                .iter()
                .position(|b| b == "minecraft:plains")
                .unwrap_or(0) as u32;
        }
    }

    /// Schedule meshing for changed chunks and upload finished meshes. `center` is the
    /// player's chunk; closer chunks are meshed first.
    pub fn update(&mut self, world: &mut World, renderer: &mut Renderer, center: (i32, i32)) {
        for (x, z) in world.take_removed() {
            renderer.remove_chunk(x, z);
            self.pending.remove(&(x, z));
            self.meshed.remove(&(x, z));
        }
        for (x, z) in world.take_dirty() {
            // A chunk's border (faces, and smooth lighting two blocks out, corners included)
            // depends on all eight neighbours, so they remesh too.
            for (dx, dz) in [
                (0, 0),
                (1, 0),
                (-1, 0),
                (0, 1),
                (0, -1),
                (1, 1),
                (1, -1),
                (-1, 1),
                (-1, -1),
            ] {
                if world.chunk(x + dx, z + dz).is_some() {
                    self.pending.insert((x + dx, z + dz));
                }
            }
        }
        // Edited sections of meshed columns go ahead of everything else.
        let (min_sy, count) = (world.shape.min_y >> 4, world.shape.sections() as i32);
        let mut areas: Vec<((i32, i32), Arc<mc_world::ChunkArea>)> = Vec::new();
        for (x, sy, z) in world.take_dirty_sections() {
            if !self.meshed.contains(&(x, z))
                || self.pending.contains(&(x, z))
                || !(min_sy..min_sy + count).contains(&sy)
            {
                continue;
            }
            let key = (x, sy, z);
            if world.section_empty(x, sy, z) {
                renderer.upload_section(&SectionUpload {
                    key,
                    faces: [&[]; 2],
                    quads: [&[]; 3],
                    visibility: mc_mesh::mesher::ALL_VISIBLE,
                });
                continue;
            }
            let area = match areas.iter().find(|a| a.0 == (x, z)) {
                Some(a) => a.1.clone(),
                None => {
                    let Some(a) = world.area(x, z).map(Arc::new) else {
                        continue;
                    };
                    areas.push(((x, z), a.clone()));
                    a
                }
            };
            self.workers.submit_urgent(MeshJob {
                key,
                area,
                env: self.env.clone(),
                generation: self.generation,
            });
            self.stats.in_flight += 1;
        }
        // Like vanilla, only mesh a chunk once all four neighbours are present.
        let mut ready: Vec<(i32, i32)> = self
            .pending
            .iter()
            .copied()
            .filter(|&(x, z)| {
                [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .all(|(dx, dz)| world.chunk(x + dx, z + dz).is_some())
            })
            .collect();
        ready.sort_by_key(|&(x, z)| (x - center.0).pow(2) + (z - center.1).pow(2));
        let mut budget = SUBMIT_BUDGET;
        for (x, z) in ready {
            if budget == 0 {
                break;
            }
            self.pending.remove(&(x, z));
            self.meshed.insert((x, z));
            renderer.column_ready(x, z, min_sy, count as usize);
            let Some(area) = world.area(x, z).map(Arc::new) else {
                continue;
            };
            for sy in min_sy..min_sy + count {
                let key = (x, sy, z);
                if world.section_empty(x, sy, z) {
                    // Nothing to draw, and nothing in the way of the occlusion walk.
                    renderer.upload_section(&SectionUpload {
                        key,
                        faces: [&[]; 2],
                        quads: [&[]; 3],
                        visibility: mc_mesh::mesher::ALL_VISIBLE,
                    });
                    continue;
                }
                self.workers.submit(MeshJob {
                    key,
                    area: area.clone(),
                    env: self.env.clone(),
                    generation: self.generation,
                });
                self.stats.in_flight += 1;
                budget = budget.saturating_sub(1);
            }
        }
        while let Ok(r) = self.workers.results.try_recv() {
            self.stats.in_flight = self.stats.in_flight.saturating_sub(1);
            if r.generation != self.generation {
                continue;
            }
            self.stats.meshed += 1;
            self.stats.mesh_time += r.time;
            let (f, q) = (&r.mesh.faces, &r.mesh.quads);
            renderer.upload_section(&SectionUpload {
                key: r.mesh.key,
                faces: [as_bytes(&f[0]), as_bytes(&f[1])],
                quads: [as_bytes(&q[0]), as_bytes(&q[1]), as_bytes(&q[2])],
                visibility: r.mesh.visibility,
            });
        }
        self.stats.pending_chunks = self.pending.len();
    }
}

pub type Mat4 = [[f32; 4]; 4];

fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut o = [[0.0; 4]; 4];
    for (c, col) in o.iter_mut().enumerate() {
        for (r, v) in col.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[k][r] * b[c][k]).sum();
        }
    }
    o
}

/// Camera-relative view-projection for a player looking along Minecraft yaw/pitch (degrees;
/// yaw 0 faces south (+Z), 90 west; positive pitch looks down).
pub fn view_proj(yaw: f32, pitch: f32, aspect: f32, fov_y: f32, far: f32, bob: &Mat4) -> Mat4 {
    let (yaw, pitch) = (yaw.to_radians(), pitch.clamp(-89.9, 89.9).to_radians());
    let f = [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ];
    // Right-handed look-at from the origin: the camera looks down its -Z.
    let z = [-f[0], -f[1], -f[2]];
    let up = [0.0, 1.0, 0.0];
    let cross = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let norm = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
        [v[0] / l, v[1] / l, v[2] / l]
    };
    let x = norm(cross(up, z));
    let y = cross(z, x);
    let view = [
        [x[0], y[0], z[0], 0.0],
        [x[1], y[1], z[1], 0.0],
        [x[2], y[2], z[2], 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    // View bobbing sits between the projection and the camera rotation, like vanilla's.
    mul(&perspective(aspect, fov_y, far), &mul(bob, &view))
}

/// `GameRenderer.getProjectionMatrix`: near plane 0.05.
fn perspective(aspect: f32, fov_y: f32, far: f32) -> Mat4 {
    let near = 0.05;
    let t = 1.0 / (fov_y.to_radians() / 2.0).tan();
    [
        [t / aspect, 0.0, 0.0, 0.0],
        [0.0, t, 0.0, 0.0],
        [0.0, 0.0, far / (near - far), -1.0],
        [0.0, 0.0, near * far / (near - far), 0.0],
    ]
}

#[cfg(test)]
const IDENTITY: Mat4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// `GameRenderer.bobView` (column-major): the view sways and dips with each step, from the
/// player's `walkDist` and `bob` interpolated to the frame.
pub fn bob_view(walk: f32, old_walk: f32, bob: f32, old_bob: f32, partial: f32) -> Mat4 {
    use std::f32::consts::PI;
    let f = walk - old_walk;
    let f1 = -(walk + f * partial);
    let f2 = old_bob + (bob - old_bob) * partial;
    let (s, c) = ((f1 * PI).sin(), (f1 * PI).cos());
    let t = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [s * f2 * 0.5, -(c * f2).abs(), 0.0, 1.0],
    ];
    let (zs, zc) = (s * f2 * 3.0).to_radians().sin_cos();
    let rz = [
        [zc, zs, 0.0, 0.0],
        [-zs, zc, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let (xs, xc) = (((f1 * PI - 0.2).cos() * f2).abs() * 5.0)
        .to_radians()
        .sin_cos();
    let rx = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, xc, xs, 0.0],
        [0.0, -xs, xc, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    mul(&t, &mul(&rz, &rx))
}

/// The hand's projection: field of view 70 without dynamic changes, then the view bobbing.
/// Hand vertices are built in camera-relative world orientation (so entity shading applies),
/// hence the camera rotation is included.
pub fn hand_proj(yaw: f32, pitch: f32, aspect: f32, far: f32, bob: &Mat4) -> Mat4 {
    view_proj(yaw, pitch, aspect, 70.0, far, bob)
}

/// The outline shape's boxes of the block at `pos`, relative to the camera at `eye`.
pub fn outline_boxes(world: &World, pos: [i32; 3], eye: [f64; 3]) -> Vec<[f32; 6]> {
    let state = world.block(pos[0], pos[1], pos[2]);
    let mut origin = [pos[0] as f64, pos[1] as f64, pos[2] as f64];
    if state.has_flag(mc_world::physics::flags::OFFSET_OUTLINE) {
        let o = state.offset_at(pos[0], pos[2]);
        origin = [origin[0] + o[0], origin[1] + o[1], origin[2] + o[2]];
    }
    let rel = |a: usize, v: f64| (origin[a] + v - eye[a]) as f32;
    state
        .outline_shape()
        .boxes
        .iter()
        .map(|b| {
            [
                rel(0, b[0]),
                rel(1, b[1]),
                rel(2, b[2]),
                rel(0, b[3]),
                rel(1, b[4]),
                rel(2, b[5]),
            ]
        })
        .collect()
}

/// The camera and fog for a frame.
pub fn world_frame(
    eye: [f64; 3],
    yaw: f32,
    pitch: f32,
    aspect: f32,
    render_distance: i32,
    fog: &crate::env::Fog,
    bob: &Mat4,
) -> WorldFrame {
    let end = render_distance as f32 * 16.0;
    WorldFrame {
        // GameRenderer.getDepthFar: four times the render distance (the sky disc is 512 out).
        view_proj: view_proj(yaw, pitch, aspect, 70.0, end * 4.0, bob),
        camera: eye,
        fog_color: fog.color,
        fog_start: fog.start,
        fog_end: fog.end,
        fog_cylinder: fog.cylinder,
        sky_fog: [fog.sky_start, fog.sky_end],
        render_distance,
        lightmap: None,
        weather: [Vec::new(), Vec::new()],
        sky: None,
        clouds: None,
        outline: Vec::new(),
        entities: Vec::new(),
        hand: Vec::new(),
        hand_proj: hand_proj(yaw, pitch, aspect, end * 4.0, bob),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(m: &Mat4, p: [f32; 3]) -> [f32; 3] {
        let v = [p[0], p[1], p[2], 1.0];
        let o: [f32; 4] = std::array::from_fn(|r| (0..4).map(|c| m[c][r] * v[c]).sum());
        [o[0] / o[3], o[1] / o[3], o[2] / o[3]]
    }

    #[test]
    fn yaw_zero_looks_south() {
        let m = view_proj(0.0, 0.0, 1.0, 70.0, 100.0, &IDENTITY);
        let ahead = project(&m, [0.0, 0.0, 10.0]);
        assert!(
            ahead[0].abs() < 1e-4 && ahead[1].abs() < 1e-4,
            "south is screen center: {ahead:?}"
        );
        assert!((0.0..1.0).contains(&ahead[2]));
        // East (+X) is on the left when facing south.
        assert!(project(&m, [5.0, 0.0, 10.0])[0] < 0.0);
        // Positive pitch looks down: a point below ends up at screen center.
        let down = view_proj(0.0, 45.0, 1.0, 70.0, 100.0, &IDENTITY);
        let p = project(&down, [0.0, -10.0, 10.0]);
        assert!(p[0].abs() < 1e-3 && p[1].abs() < 1e-3, "{p:?}");
        // Yaw 90 faces west (-X).
        let west = view_proj(90.0, 0.0, 1.0, 70.0, 100.0, &IDENTITY);
        let p = project(&west, [-10.0, 0.0, 0.0]);
        assert!(p[0].abs() < 1e-3 && p[1].abs() < 1e-3, "{p:?}");
    }
}
