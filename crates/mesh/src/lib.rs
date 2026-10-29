//! CPU side of world rendering: block models and the texture atlas from the user's jar, and
//! chunk-section meshing on worker threads. The GPU side lives in `mc-render`.

pub mod atlas;
pub mod entity;
pub mod items;
pub mod mesher;
pub mod models;

use atlas::{Atlas, Layer};
use mc_assets::{Assets, Image};
use mc_world::registry::{self, BlockState};
use mc_world::{BiomeClimate, Neighborhood};
use mesher::{BiomeColors, SectionMesh};
use models::{BakedState, Baker, Dir, Tint};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub use mesher::{FaceQuad, QuadVertex};

/// Everything needed to mesh any block state.
pub struct BlockModels {
    pub states: Vec<BakedState>,
    /// Per state, bit per `Dir` the state fully covers with an opaque face (neighbours facing
    /// it are culled).
    pub occludes: Vec<u8>,
    pub tints: Vec<Tint>,
    pub atlas: Atlas,
    pub water_sprite: u16,
    pub lava_sprite: u16,
    pub grass_colormap: Option<Image>,
    pub foliage_colormap: Option<Image>,
    pub stats: LoadStats,
}

#[derive(Clone, Debug, Default)]
pub struct LoadStats {
    pub states: usize,
    pub quads: usize,
    pub sprites: usize,
    pub missing_models: usize,
    pub missing_textures: usize,
    pub load_time: Duration,
}

fn covers_face(q: &models::BakedQuad, d: Dir) -> bool {
    let a = match d {
        Dir::West | Dir::East => 0,
        Dir::Down | Dir::Up => 1,
        _ => 2,
    };
    let plane = if matches!(d, Dir::Up | Dir::South | Dir::East) {
        1.0
    } else {
        0.0
    };
    if q.pos.iter().any(|p| (p[a] - plane).abs() > 1e-4) {
        return false;
    }
    (0..3).filter(|&ax| ax != a).all(|ax| {
        let (lo, hi) = q.pos.iter().fold((f32::MAX, f32::MIN), |(l, h), p| {
            (l.min(p[ax]), h.max(p[ax]))
        });
        lo < 1e-4 && hi > 1.0 - 1e-4
    })
}

impl BlockModels {
    pub fn load(assets: &Assets) -> BlockModels {
        let t = Instant::now();
        let mut baker = Baker::new(assets);
        let states = baker.bake_all();
        let water_sprite = baker.sprite("block/water_still");
        let lava_sprite = baker.sprite("block/lava_still");
        let atlas = Atlas::build(assets, &baker.sprites);
        let occludes = states
            .iter()
            .map(|s| {
                let mut mask = 0u8;
                for q in &s.quads {
                    if let Some(c) = q.cull {
                        if atlas.layers[q.sprite as usize] == Layer::Solid && covers_face(q, c) {
                            mask |= c.bit();
                        }
                    }
                }
                mask
            })
            .collect();
        let tints = (0..registry::state_count())
            .map(|i| models::tint_of(BlockState(i as u16)))
            .collect();
        let stats = LoadStats {
            states: states.len(),
            quads: states.iter().map(|s| s.quads.len()).sum(),
            sprites: baker.sprites.len(),
            missing_models: baker.missing_models,
            missing_textures: atlas.missing.len(),
            load_time: t.elapsed(),
        };
        BlockModels {
            states,
            occludes,
            tints,
            atlas,
            water_sprite,
            lava_sprite,
            grass_colormap: assets.texture("colormap/grass"),
            foliage_colormap: assets.texture("colormap/foliage"),
            stats,
        }
    }

    fn colormap(map: &Option<Image>, temperature: f32, downfall: f32, fallback: u32) -> u32 {
        let Some(m) = map else { return fallback };
        let t = temperature.clamp(0.0, 1.0);
        let d = downfall.clamp(0.0, 1.0) * t;
        let x = ((1.0 - t) * 255.0) as u32;
        let y = ((1.0 - d) * 255.0) as u32;
        if x >= m.width || y >= m.height {
            return fallback;
        }
        let p = m.pixel(x, y);
        (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32
    }

    /// Grass, foliage and water colour per biome (vanilla `BiomeColors`, without blending).
    pub fn biome_colors(&self, climate: &[BiomeClimate]) -> BiomeColors {
        climate
            .iter()
            .map(|c| {
                let mut grass = c.grass_color.unwrap_or_else(|| {
                    Self::colormap(&self.grass_colormap, c.temperature, c.downfall, 0x91BD59)
                });
                match c.grass_modifier {
                    1 => grass = ((grass & 0xFEFEFE) + 0x28340A) >> 1,
                    2 => grass = 0x6A7039,
                    _ => {}
                }
                let foliage = c.foliage_color.unwrap_or_else(|| {
                    Self::colormap(&self.foliage_colormap, c.temperature, c.downfall, 0x77AB2F)
                });
                [grass, foliage, c.water_color]
            })
            .collect()
    }
}

/// A meshing request: section key, its neighbourhood, and the biome colours to use.
pub struct MeshJob {
    pub key: (i32, i32, i32),
    pub neighborhood: Neighborhood,
    pub colors: Arc<BiomeColors>,
    /// Bumped when the world resets, so stale results can be dropped.
    pub generation: u64,
}

pub struct MeshResult {
    pub mesh: SectionMesh,
    pub generation: u64,
    pub time: Duration,
}

/// A small pool of meshing threads.
pub struct MeshWorkers {
    jobs: Option<Sender<MeshJob>>,
    pub results: Receiver<MeshResult>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl MeshWorkers {
    pub fn new(models: Arc<BlockModels>, threads: usize) -> MeshWorkers {
        let (job_tx, job_rx) = channel::<MeshJob>();
        let (res_tx, res_rx) = channel();
        let job_rx = Arc::new(Mutex::new(job_rx));
        let threads = (0..threads.max(1))
            .map(|i| {
                let (rx, tx, models) = (job_rx.clone(), res_tx.clone(), models.clone());
                std::thread::Builder::new()
                    .name(format!("mc-mesh-{i}"))
                    .spawn(move || loop {
                        let job = match rx.lock().unwrap().recv() {
                            Ok(j) => j,
                            Err(_) => return,
                        };
                        let t = Instant::now();
                        let mesh =
                            mesher::mesh_section(&models, &job.neighborhood, &job.colors, job.key);
                        if tx
                            .send(MeshResult {
                                mesh,
                                generation: job.generation,
                                time: t.elapsed(),
                            })
                            .is_err()
                        {
                            return;
                        }
                    })
                    .expect("spawn mesh worker")
            })
            .collect();
        MeshWorkers {
            jobs: Some(job_tx),
            results: res_rx,
            threads,
        }
    }

    pub fn submit(&self, job: MeshJob) {
        if let Some(tx) = &self.jobs {
            let _ = tx.send(job);
        }
    }
}

impl Drop for MeshWorkers {
    fn drop(&mut self) {
        self.jobs = None;
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}
