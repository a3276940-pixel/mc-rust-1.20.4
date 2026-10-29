//! Loaded chunks for the current dimension, with block/light updates and distance-based unloading.

use crate::chunk::{BlockEntity, Chunk, LightData, WorldShape};
use crate::registry::BlockState;
use mc_protocol::codec::{BlockPos, Reader, Result};
use mc_protocol::nbt::Nbt;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Width of the border around a meshing neighbourhood. Smooth lighting looks two blocks out
/// from a face (the block in front of a corner neighbour).
pub const BORDER: usize = 2;
/// Side length of a meshing neighbourhood: 16 plus the border on both sides.
pub const N: usize = 16 + 2 * BORDER;
const N3: usize = N * N * N;
/// Side length of the biome grid around a section, in 4x4x4 cells ("quarts"): cells -1..=4
/// relative to the section, everything vanilla's biome zoom and 5x5 blending can reach.
pub const BQ: usize = 6;

/// A section with its border. Index `(y * N + z) * N + x`, where `BORDER` is the section's
/// first block.
pub struct Neighborhood {
    pub blocks: Vec<u16>,
    pub sky: Vec<u8>,
    pub block_light: Vec<u8>,
    /// Biome id per quart, index `(qy * BQ + qz) * BQ + qx` for quarts -1..=4 relative to the
    /// section. `u32::MAX` where no chunk is loaded (vanilla's client uses plains there).
    pub biomes: Vec<u32>,
}

pub struct World {
    pub shape: WorldShape,
    /// Shared so meshing threads can read a snapshot while the client keeps updating; a
    /// chunk being meshed is copied on its next change.
    chunks: HashMap<(i32, i32), Arc<Chunk>>,
    center: (i32, i32),
    view_distance: i32,
    /// Chunks that changed since the last `take_dirty` (to remesh).
    dirty: Vec<(i32, i32)>,
    /// Sections changed by block or light updates since the last `take_dirty_sections`.
    dirty_sections: HashSet<(i32, i32, i32)>,
    /// Chunks dropped since the last `take_removed` (to free their meshes).
    removed: Vec<(i32, i32)>,
}

impl World {
    pub fn new(shape: WorldShape, view_distance: i32) -> Self {
        World {
            shape,
            chunks: HashMap::new(),
            center: (0, 0),
            view_distance,
            dirty: Vec::new(),
            dirty_sections: HashSet::new(),
            removed: Vec::new(),
        }
    }

    /// Dimension change or respawn: drop everything.
    pub fn reset(&mut self, shape: WorldShape) {
        self.shape = shape;
        self.removed.extend(self.chunks.keys().copied());
        self.chunks.clear();
        self.dirty.clear();
        self.dirty_sections.clear();
    }

    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    pub fn chunk(&self, x: i32, z: i32) -> Option<&Chunk> {
        self.chunks.get(&(x, z)).map(|c| &**c)
    }

    pub fn chunks(&self) -> impl Iterator<Item = &Chunk> {
        self.chunks.values().map(|c| &**c)
    }

    /// Parse and store a Chunk Data packet body. Returns its coordinates.
    pub fn load_chunk(&mut self, body: &[u8]) -> Result<(i32, i32)> {
        let c = Chunk::parse(body, self.shape)?;
        let key = (c.x, c.z);
        self.chunks.insert(key, Arc::new(c));
        self.mark(key);
        Ok(key)
    }

    pub fn unload(&mut self, x: i32, z: i32) {
        if self.chunks.remove(&(x, z)).is_some() {
            self.removed.push((x, z));
        }
    }

    /// Set Center Chunk. Chunks well outside the view distance are dropped even if the server
    /// never sends Unload Chunk for them (vanilla client keeps a margin of a few chunks).
    pub fn set_center(&mut self, x: i32, z: i32) {
        self.center = (x, z);
        self.evict();
    }

    pub fn set_view_distance(&mut self, d: i32) {
        self.view_distance = d;
        self.evict();
    }

    fn evict(&mut self) {
        let (cx, cz) = self.center;
        let keep = self.view_distance + 3;
        let removed = &mut self.removed;
        self.chunks.retain(|&(x, z), _| {
            let keep_it = (x - cx).abs() <= keep && (z - cz).abs() <= keep;
            if !keep_it {
                removed.push((x, z));
            }
            keep_it
        });
    }

    fn mark(&mut self, key: (i32, i32)) {
        if !self.dirty.contains(&key) {
            self.dirty.push(key);
        }
    }

    pub fn take_dirty(&mut self) -> Vec<(i32, i32)> {
        std::mem::take(&mut self.dirty)
    }

    /// Sections to remesh after block and light changes (chunks loaded since are in
    /// `take_dirty` instead).
    pub fn take_dirty_sections(&mut self) -> Vec<(i32, i32, i32)> {
        self.dirty_sections.drain().collect()
    }

    /// A block changed: every section within two blocks of it is meshed differently (faces,
    /// and the smooth lighting that looks two blocks out).
    fn mark_block(&mut self, x: i32, y: i32, z: i32) {
        for sx in (x - 2) >> 4..=(x + 2) >> 4 {
            for sy in (y - 2) >> 4..=(y + 2) >> 4 {
                for sz in (z - 2) >> 4..=(z + 2) >> 4 {
                    self.dirty_sections.insert((sx, sy, sz));
                }
            }
        }
    }

    pub fn take_removed(&mut self) -> Vec<(i32, i32)> {
        std::mem::take(&mut self.removed)
    }

    /// The chunk and its eight neighbours as they are now, for meshing on another thread.
    /// `None` if the chunk is absent.
    pub fn area(&self, cx: i32, cz: i32) -> Option<ChunkArea> {
        self.chunks.get(&(cx, cz))?;
        Some(ChunkArea {
            shape: self.shape,
            center: (cx, cz),
            chunks: std::array::from_fn(|dz| {
                std::array::from_fn(|dx| {
                    self.chunks
                        .get(&(cx + dx as i32 - 1, cz + dz as i32 - 1))
                        .cloned()
                })
            }),
        })
    }

    /// Section `sy` (absolute section y, i.e. block y >> 4) of chunk (cx, cz) with its border,
    /// for meshing. `None` if the chunk is absent.
    pub fn neighborhood(&self, cx: i32, sy: i32, cz: i32) -> Option<Neighborhood> {
        Some(self.area(cx, cz)?.neighborhood(sy))
    }

    /// Biome id of a quart (4x4x4 cell), `ChunkAccess.getNoiseBiome`: y is clamped to the
    /// dimension's range. `u32::MAX` if the chunk isn't loaded.
    pub fn noise_biome(&self, qx: i32, qy: i32, qz: i32) -> u32 {
        let Some(c) = self.chunks.get(&(qx >> 2, qz >> 2)) else {
            return u32::MAX;
        };
        let lo = self.shape.min_y >> 2;
        let hi = lo + (self.shape.height >> 2) - 1;
        let y = qy.clamp(lo, hi) * 4;
        c.biome(((qx & 3) * 4) as usize, y, ((qz & 3) * 4) as usize)
    }

    /// True if the section holds no blocks at all (nothing to mesh).
    pub fn section_empty(&self, cx: i32, sy: i32, cz: i32) -> bool {
        let Some(c) = self.chunks.get(&(cx, cz)) else {
            return true;
        };
        let i = sy - (self.shape.min_y >> 4);
        i < 0 || i as usize >= c.sections.len() || c.sections[i as usize].block_count == 0
    }

    pub fn block(&self, x: i32, y: i32, z: i32) -> BlockState {
        match self.chunks.get(&(x >> 4, z >> 4)) {
            Some(c) => c.block((x & 15) as usize, y, (z & 15) as usize),
            None => BlockState::AIR,
        }
    }

    pub fn set_block(&mut self, x: i32, y: i32, z: i32, state: BlockState) -> bool {
        let key = (x >> 4, z >> 4);
        match self.chunks.get_mut(&key) {
            Some(c) => {
                Arc::make_mut(c).set_block((x & 15) as usize, y, (z & 15) as usize, state);
                self.mark_block(x, y, z);
                true
            }
            None => false,
        }
    }

    /// Block Entity Data: replace the NBT of the block entity at a position (creating the
    /// entry if the block change that made it hasn't been seen).
    pub fn set_block_entity_data(&mut self, x: i32, y: i32, z: i32, kind: i32, data: Option<Nbt>) {
        let Some(c) = self.chunks.get_mut(&(x >> 4, z >> 4)) else {
            return;
        };
        let c = Arc::make_mut(c);
        let (bx, by, bz) = ((x & 15) as u8, y as i16, (z & 15) as u8);
        match c
            .block_entities
            .iter_mut()
            .find(|b| (b.x, b.y, b.z) == (bx, by, bz))
        {
            Some(b) => {
                b.kind = kind;
                b.data = data;
            }
            None => c.block_entities.push(BlockEntity {
                x: bx,
                y: by,
                z: bz,
                kind,
                data,
            }),
        }
    }

    /// Block Update (play 0x09) body: position, VarInt state.
    pub fn apply_block_update(&mut self, body: &[u8]) -> Result<BlockPos> {
        let mut r = Reader::new(body);
        let pos = r.position_packed()?;
        let state = r.varint()?;
        r.expect_end("block update")?;
        self.set_block(pos.x, pos.y, pos.z, BlockState(state as u16));
        Ok(pos)
    }

    /// Update Section Blocks (play 0x47) body: packed section position, then VarLongs of
    /// (state << 12 | x << 8 | z << 4 | y). Returns the number of blocks changed.
    pub fn apply_section_update(&mut self, body: &[u8]) -> Result<usize> {
        let mut r = Reader::new(body);
        let sp = r.i64()?;
        let (sx, sy, sz) = (
            (sp >> 42) as i32,
            (sp << 44 >> 44) as i32,
            (sp << 22 >> 42) as i32,
        );
        let n = r.len("section blocks", 4096)?;
        for _ in 0..n {
            let v = r.varlong()?;
            let state = (v >> 12) as u16;
            let (lx, lz, ly) = ((v >> 8) & 15, (v >> 4) & 15, v & 15);
            self.set_block(
                sx * 16 + lx as i32,
                sy * 16 + ly as i32,
                sz * 16 + lz as i32,
                BlockState(state),
            );
        }
        r.expect_end("update section blocks")?;
        Ok(n)
    }

    /// Update Light (play 0x28) body: VarInt chunk x, VarInt chunk z, light data.
    pub fn apply_light_update(&mut self, body: &[u8]) -> Result<(i32, i32)> {
        let mut r = Reader::new(body);
        let x = r.varint()?;
        let z = r.varint()?;
        let light = LightData::read(&mut r)?;
        r.expect_end("update light")?;
        if let Some(c) = self.chunks.get_mut(&(x, z)) {
            // Light entry i covers section min - 1 + i. A changed section and every section
            // around it (which read its light for their borders) are remeshed.
            let first = (self.shape.min_y >> 4) - 1;
            let changed: Vec<i32> = (0..c.sky_light.len())
                .filter(|&i| light.touches(i))
                .map(|i| first + i as i32)
                .collect();
            let c = Arc::make_mut(c);
            light.apply(&mut c.sky_light, &mut c.block_light)?;
            for sy in changed {
                for dx in -1..=1 {
                    for dz in -1..=1 {
                        for dy in -1..=1 {
                            self.dirty_sections.insert((x + dx, sy + dy, z + dz));
                        }
                    }
                }
            }
        }
        Ok((x, z))
    }

    pub fn heap_bytes(&self) -> usize {
        self.chunks.values().map(|c| c.heap_bytes()).sum::<usize>()
            + self.chunks.capacity() * (std::mem::size_of::<Chunk>() + 8)
    }
}

/// A chunk and its eight neighbours (absent ones `None`), shared with meshing threads.
pub struct ChunkArea {
    shape: WorldShape,
    center: (i32, i32),
    /// Indexed `[dz + 1][dx + 1]`.
    chunks: [[Option<Arc<Chunk>>; 3]; 3],
}

impl ChunkArea {
    /// Section `sy` of the centre chunk plus its border from neighbouring sections and chunks.
    pub fn neighborhood(&self, sy: i32) -> Neighborhood {
        let mut n = Neighborhood {
            blocks: vec![0; N3],
            sky: vec![0; N3],
            block_light: vec![0; N3],
            biomes: vec![u32::MAX; BQ * BQ * BQ],
        };
        let y0 = sy * 16;
        let b = BORDER as i32;
        for ly in 0..N {
            let y = y0 + ly as i32 - b;
            for lz in 0..N {
                let wz = lz as i32 - b;
                let (dz, z) = (((wz >> 4) + 1) as usize, (wz & 15) as usize);
                for lx in 0..N {
                    let wx = lx as i32 - b;
                    let (dx, x) = (((wx >> 4) + 1) as usize, (wx & 15) as usize);
                    let i = (ly * N + lz) * N + lx;
                    match &self.chunks[dz][dx] {
                        Some(c) => {
                            n.blocks[i] = c.block(x, y, z).0;
                            n.sky[i] = c.sky_light(x, y, z);
                            n.block_light[i] = c.block_light(x, y, z);
                        }
                        // Missing neighbours: air in full daylight, so border faces are drawn and lit.
                        None => n.sky[i] = 15,
                    }
                }
            }
        }
        let (cx, cz) = self.center;
        let (qx0, qy0, qz0) = (cx * 4 - 1, sy * 4 - 1, cz * 4 - 1);
        let lo = self.shape.min_y >> 2;
        let hi = lo + (self.shape.height >> 2) - 1;
        for qy in 0..BQ {
            for qz in 0..BQ {
                for qx in 0..BQ {
                    let (x, z) = (qx0 + qx as i32, qz0 + qz as i32);
                    let chunk =
                        &self.chunks[((z >> 2) - cz + 1) as usize][((x >> 2) - cx + 1) as usize];
                    // ChunkAccess.getNoiseBiome clamps y to the dimension.
                    let y = (qy0 + qy as i32).clamp(lo, hi) * 4;
                    n.biomes[(qy * BQ + qz) * BQ + qx] = chunk.as_ref().map_or(u32::MAX, |c| {
                        c.biome(((x & 3) * 4) as usize, y, ((z & 3) * 4) as usize)
                    });
                }
            }
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_protocol::Writer;

    fn real_chunk() -> Vec<u8> {
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/vanilla_net_5_-2.bin"
        ))
        .unwrap()
    }

    /// The fixture body with its chunk coordinates rewritten.
    fn chunk_at(x: i32, z: i32) -> Vec<u8> {
        let mut b = real_chunk();
        b[0..4].copy_from_slice(&x.to_be_bytes());
        b[4..8].copy_from_slice(&z.to_be_bytes());
        b
    }

    #[test]
    fn load_query_unload() {
        let mut w = World::new(WorldShape::OVERWORLD, 8);
        assert_eq!(w.load_chunk(&real_chunk()).unwrap(), (5, -2));
        assert_eq!(w.block(80, -64, -32).name(), "bedrock");
        assert!(
            w.block(1000, 70, 1000).is_air(),
            "unloaded chunks read as air"
        );
        assert_eq!(w.take_dirty(), vec![(5, -2)]);
        w.unload(5, -2);
        assert!(w.is_empty());
    }

    #[test]
    fn evicts_far_chunks_on_center_move() {
        let mut w = World::new(WorldShape::OVERWORLD, 2);
        for x in -6..=6 {
            w.load_chunk(&chunk_at(x, 0)).unwrap();
        }
        assert_eq!(w.len(), 13);
        w.set_center(0, 0);
        assert_eq!(w.len(), 11, "keeps view distance + 3 = 5 chunks each side");
        w.set_center(20, 0);
        assert!(w.is_empty());
    }

    #[test]
    fn block_and_section_updates() {
        let mut w = World::new(WorldShape::OVERWORLD, 8);
        w.load_chunk(&real_chunk()).unwrap();
        w.take_dirty();
        let diamond = BlockState::from_name("diamond_block", &[]).unwrap();

        let mut b = Writer::new();
        b.position_packed(BlockPos {
            x: 81,
            y: 200,
            z: -31,
        })
        .varint(diamond.0 as i32);
        w.apply_block_update(&b.buf).unwrap();
        assert_eq!(w.block(81, 200, -31), diamond);
        // Only the sections within two blocks of the change remesh, not whole chunks.
        assert!(w.take_dirty().is_empty());
        let mut dirty = w.take_dirty_sections();
        dirty.sort();
        assert_eq!(
            dirty,
            vec![(4, 12, -3), (4, 12, -2), (5, 12, -3), (5, 12, -2)]
        );

        // Section (5, 12, -2) = blocks y 192..207; set two blocks, one back to air.
        let sp: i64 = ((5i64 & 0x3F_FFFF) << 42) | ((-2i64 & 0x3F_FFFF) << 20) | (12 & 0xF_FFFF);
        let gold = BlockState::from_name("gold_block", &[]).unwrap();
        let mut b = Writer::new();
        b.i64(sp).varint(2);
        b.varlong((gold.0 as i64) << 12 | (3 << 8) | (4 << 4) | 5); // local x3 z4 y5
        b.varlong(1 << 8 | 1 << 4 | 8); // (1, 200, 1) -> air (state 0)
        assert_eq!(w.apply_section_update(&b.buf).unwrap(), 2);
        assert_eq!(w.block(83, 197, -28), gold);
        assert!(w.block(81, 200, -31).is_air());
    }

    /// The heightmap worked out from the blocks matches the one the vanilla server sent, and
    /// follows block changes.
    #[test]
    fn motion_blocking_heightmap_matches_server() {
        let mut w = World::new(WorldShape::OVERWORLD, 8);
        w.load_chunk(&real_chunk()).unwrap();
        let c = w.chunk(5, -2).unwrap();
        let Some(mc_protocol::nbt::Nbt::LongArray(packed)) = c
            .heightmaps
            .as_ref()
            .and_then(|h| h.get("MOTION_BLOCKING"))
            .cloned()
        else {
            panic!("no MOTION_BLOCKING heightmap")
        };
        // 9 bits per column (heights 0..=384), 7 per long, no value split across longs.
        for i in 0..256 {
            let v = (packed[i / 7] >> ((i % 7) * 9)) & 511;
            assert_eq!(c.motion_blocking[i], v as i32 - 64, "column {i}");
        }
        let (x, z) = (5 * 16 + 3, -2 * 16 + 4);
        let top = c.motion_blocking[4 * 16 + 3];
        w.set_block(x, top + 5, z, BlockState::from_name("stone", &[]).unwrap());
        assert_eq!(w.chunk(5, -2).unwrap().motion_blocking[4 * 16 + 3], top + 6);
        w.set_block(x, top + 5, z, BlockState::AIR);
        assert_eq!(w.chunk(5, -2).unwrap().motion_blocking[4 * 16 + 3], top);
    }

    #[test]
    fn set_block_keeps_counts() {
        let mut w = World::new(WorldShape::OVERWORLD, 8);
        w.load_chunk(&real_chunk()).unwrap();
        let stone = BlockState(1);
        let before = w.chunk(5, -2).unwrap().sections[20].block_count;
        assert!(w.set_block(80, 260, -32, stone)); // section 20 spans y 256..271, empty air
        assert_eq!(w.chunk(5, -2).unwrap().sections[20].block_count, before + 1);
        assert!(w.set_block(80, 260, -32, BlockState::AIR));
        assert_eq!(w.chunk(5, -2).unwrap().sections[20].block_count, before);
        assert!(!w.set_block(5000, 64, 5000, stone), "no chunk there");
    }
}
