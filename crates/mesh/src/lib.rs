//! CPU side of world rendering: block models and the texture atlas from the user's jar, and
//! chunk-section meshing on worker threads. The GPU side lives in `mc-render`.

pub mod atlas;
pub mod block_entity;
pub mod entity;
pub mod held;
pub mod items;
pub mod mesher;
pub mod models;
mod render_layers;
pub mod vehicles;

use atlas::{Atlas, Layer};
use mc_assets::{Assets, Image};
use mc_world::registry::{self, BlockState};
use mc_world::{BiomeClimate, ChunkArea};
use mesher::{MeshEnv, SectionMesh};
use models::{BakedState, Baker, Tint};
use std::collections::VecDeque;
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub use mesher::{FaceQuad, QuadVertex};

/// Everything needed to mesh any block state.
pub struct BlockModels {
    pub states: Vec<BakedState>,
    /// Chunk render layer per state (`ItemBlockRenderTypes`).
    pub layers: Vec<Layer>,
    pub tints: Vec<Tint>,
    pub atlas: Atlas,
    /// Still and flowing sprites.
    pub water_sprites: [u16; 2],
    pub lava_sprites: [u16; 2],
    pub water_overlay: u16,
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

impl BlockModels {
    pub fn load(assets: &Assets) -> BlockModels {
        let t = Instant::now();
        let mut baker = Baker::new(assets);
        let states = baker.bake_all();
        let water_sprites = [
            baker.sprite("block/water_still"),
            baker.sprite("block/water_flow"),
        ];
        let lava_sprites = [
            baker.sprite("block/lava_still"),
            baker.sprite("block/lava_flow"),
        ];
        let water_overlay = baker.sprite("block/water_overlay");
        let atlas = Atlas::build(assets, &baker.sprites);
        assert!(
            atlas.sprites.iter().all(|r| r.cell < 4096),
            "atlas cell index must fit 12 bits"
        );
        let layers = (0..registry::state_count())
            .map(|i| {
                let name = BlockState(i as u16).name();
                render_layers::RENDER_LAYERS
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map_or(Layer::Solid, |(_, l)| *l)
            })
            .collect();
        let tints = (0..registry::state_count())
            .map(|i| models::tint_of(BlockState(i as u16)))
            .collect();
        let stats = LoadStats {
            states: states.len(),
            quads: states.iter().map(|s| s.first_quads().count()).sum(),
            sprites: baker.sprites.len(),
            missing_models: baker.missing_models,
            missing_textures: atlas.missing.len(),
            load_time: t.elapsed(),
        };
        BlockModels {
            states,
            layers,
            tints,
            atlas,
            water_sprites,
            lava_sprites,
            water_overlay,
            grass_colormap: assets.texture("colormap/grass"),
            foliage_colormap: assets.texture("colormap/foliage"),
            stats,
        }
    }

    /// `GrassColor.get` / `FoliageColor.get`: the colormap pixel for a climate, or magenta
    /// (vanilla's out-of-range colour).
    fn colormap(map: &Option<Image>, temperature: f32, downfall: f32, fallback: u32) -> u32 {
        let Some(m) = map else { return fallback };
        let t = (temperature as f64).clamp(0.0, 1.0);
        let d = (downfall as f64).clamp(0.0, 1.0) * t;
        let x = ((1.0 - t) * 255.0) as u32;
        let y = ((1.0 - d) * 255.0) as u32;
        if x >= m.width || y >= m.height {
            return 0xFF00FF;
        }
        let p = m.pixel(x, y);
        (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32
    }

    /// Grass, foliage and water colour per biome (`Biome.getGrassColor` etc.).
    pub fn biome_colors(&self, climate: &[BiomeClimate]) -> Vec<[u32; 3]> {
        climate
            .iter()
            .map(|c| {
                let mut grass = c.grass_color.unwrap_or_else(|| {
                    Self::colormap(&self.grass_colormap, c.temperature, c.downfall, 0x91BD59)
                });
                match c.grass_modifier {
                    1 => grass = ((grass & 0xFEFEFE) + 0x28340A) >> 1,
                    // The swamp's two greens depend on the position; see `mesher::SWAMP_GRASS`.
                    2 => grass = mesher::SWAMP_GRASS,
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

/// A meshing request: section key, the chunks around it, and the world facts meshing needs.
pub struct MeshJob {
    pub key: (i32, i32, i32),
    /// Shared by every section of the column; the worker gathers the neighbourhood.
    pub area: Arc<ChunkArea>,
    pub env: Arc<MeshEnv>,
    /// Bumped when the world resets, so stale results can be dropped.
    pub generation: u64,
}

pub struct MeshResult {
    pub mesh: SectionMesh,
    pub generation: u64,
    pub time: Duration,
}

/// Jobs waiting for a meshing thread.
#[derive(Default)]
struct Queues {
    /// Sections changed by block or light updates: meshed before anything else, so edits
    /// near the player show up at once (vanilla rebuilds those synchronously).
    urgent: VecDeque<MeshJob>,
    normal: VecDeque<MeshJob>,
    closed: bool,
}

/// A small pool of meshing threads.
pub struct MeshWorkers {
    queues: Arc<(Mutex<Queues>, Condvar)>,
    pub results: Receiver<MeshResult>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl MeshWorkers {
    pub fn new(models: Arc<BlockModels>, threads: usize) -> MeshWorkers {
        let queues = Arc::new((Mutex::new(Queues::default()), Condvar::new()));
        let (res_tx, res_rx) = channel();
        let threads = (0..threads.max(1))
            .map(|i| {
                let (queues, tx, models) = (queues.clone(), res_tx.clone(), models.clone());
                std::thread::Builder::new()
                    .name(format!("mc-mesh-{i}"))
                    .spawn(move || loop {
                        let job = {
                            let (lock, ready) = &*queues;
                            let mut q = lock.lock().unwrap();
                            loop {
                                if let Some(j) =
                                    q.urgent.pop_front().or_else(|| q.normal.pop_front())
                                {
                                    break j;
                                }
                                if q.closed {
                                    return;
                                }
                                q = ready.wait(q).unwrap();
                            }
                        };
                        let t = Instant::now();
                        let n = job.area.neighborhood(job.key.1);
                        let mesh = mesher::mesh_section(&models, &n, &job.env, job.key);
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
            queues,
            results: res_rx,
            threads,
        }
    }

    fn push(&self, job: MeshJob, urgent: bool) {
        let (lock, ready) = &*self.queues;
        let mut q = lock.lock().unwrap();
        if urgent {
            q.urgent.push_back(job);
        } else {
            q.normal.push_back(job);
        }
        ready.notify_one();
    }

    pub fn submit(&self, job: MeshJob) {
        self.push(job, false);
    }

    /// Mesh this ahead of every normal job.
    pub fn submit_urgent(&self, job: MeshJob) {
        self.push(job, true);
    }
}

impl Drop for MeshWorkers {
    fn drop(&mut self) {
        let (lock, ready) = &*self.queues;
        lock.lock().unwrap().closed = true;
        ready.notify_all();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}
