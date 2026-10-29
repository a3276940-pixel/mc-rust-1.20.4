//! Chunk Data and Update Light (play 0x25) parsing into in-memory sections.

use crate::paletted::{Kind, PalettedContainer};
use crate::registry::{self, BlockState};
use mc_protocol::codec::{ProtoError, Reader, Result};
use mc_protocol::nbt::{self, Nbt};

pub const SECTION_VOLUME: usize = 4096;
pub const LIGHT_BYTES: usize = 2048;

/// Vertical extent of a dimension type and the biome registry size, from the registry codec.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldShape {
    pub min_y: i32,
    pub height: i32,
    /// Bits for direct biome ids: ceil(log2(biome registry size)).
    pub biome_bits: u8,
}

impl WorldShape {
    pub const OVERWORLD: WorldShape = WorldShape {
        min_y: -64,
        height: 384,
        biome_bits: 6,
    };

    pub fn sections(&self) -> usize {
        (self.height / 16) as usize
    }
}

#[derive(Clone)]
pub struct Section {
    /// Non-air block count as reported by the server.
    pub block_count: i16,
    pub blocks: PalettedContainer,
    pub biomes: PalettedContainer,
}

/// 2048 bytes of nibbles, or nothing when the section has no data.
pub type LightArray = Option<Box<[u8; LIGHT_BYTES]>>;

#[derive(Debug, Clone, PartialEq)]
pub struct BlockEntity {
    /// Local x/z within the chunk (0..16), absolute y.
    pub x: u8,
    pub y: i16,
    pub z: u8,
    pub kind: i32,
    pub data: Option<Nbt>,
}

#[derive(Clone)]
pub struct Chunk {
    pub x: i32,
    pub z: i32,
    pub shape: WorldShape,
    pub sections: Vec<Section>,
    pub heightmaps: Option<Nbt>,
    pub block_entities: Vec<BlockEntity>,
    /// One entry per section plus one below and one above the world (sections + 2).
    pub sky_light: Vec<LightArray>,
    pub block_light: Vec<LightArray>,
    /// Heightmap `MOTION_BLOCKING` per column (index z * 16 + x): the y just above the highest
    /// block that blocks motion or holds fluid, the world's bottom if none. Kept up to date on
    /// block changes like vanilla's client does (rain stops here).
    pub motion_blocking: Vec<i32>,
}

/// Whether a block keeps a block entity the client draws (chests, beds, signs, banners, skulls,
/// shulker boxes, bells, pots, conduits, enchanting tables, lecterns).
pub fn has_block_entity(state: BlockState) -> bool {
    static TABLE: std::sync::OnceLock<Vec<bool>> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        registry::blocks()
            .iter()
            .map(|b| {
                let n = b.name.trim_start_matches("minecraft:");
                n.ends_with("chest")
                    || n.ends_with("_bed")
                    || n.ends_with("_sign")
                    || n.ends_with("shulker_box")
                    || n.ends_with("_banner")
                    || n.ends_with("_skull")
                    || (n.ends_with("_head") && n != "piston_head")
                    || matches!(
                        n,
                        "bell" | "decorated_pot" | "conduit" | "enchanting_table" | "lectern"
                    )
            })
            .collect()
    });
    table.get(state.block_id()).copied().unwrap_or(false)
}

/// `Heightmap.Types.MOTION_BLOCKING`: blocks motion or holds fluid.
fn blocks_rain(s: BlockState) -> bool {
    s.has_flag(crate::physics::flags::BLOCKS_MOTION) || s.fluid().is_some()
}

/// Light masks and arrays shared by Chunk Data and Update Light. Arrays stay boxed so they
/// move into section slots without copying 2 KiB each.
#[allow(clippy::vec_box)]
pub struct LightData {
    pub sky_mask: Vec<u64>,
    pub block_mask: Vec<u64>,
    pub empty_sky_mask: Vec<u64>,
    pub empty_block_mask: Vec<u64>,
    pub sky: Vec<Box<[u8; LIGHT_BYTES]>>,
    pub block: Vec<Box<[u8; LIGHT_BYTES]>>,
}

fn bit(mask: &[u64], i: usize) -> bool {
    mask.get(i / 64).is_some_and(|l| (l >> (i % 64)) & 1 == 1)
}

impl LightData {
    pub fn read(r: &mut Reader) -> Result<LightData> {
        let sky_mask = r.bitset()?;
        let block_mask = r.bitset()?;
        let empty_sky_mask = r.bitset()?;
        let empty_block_mask = r.bitset()?;
        let mut arrays = |what| -> Result<Vec<Box<[u8; LIGHT_BYTES]>>> {
            let n = r.len(what, 4096 / 16 + 2)?;
            (0..n)
                .map(|_| {
                    let b = r.byte_array(LIGHT_BYTES)?;
                    let arr: [u8; LIGHT_BYTES] = b.try_into().map_err(|_| {
                        ProtoError::Malformed(format!("light array of {} bytes", b.len()))
                    })?;
                    Ok(Box::new(arr))
                })
                .collect()
        };
        let sky = arrays("sky light arrays")?;
        let block = arrays("block light arrays")?;
        Ok(LightData {
            sky_mask,
            block_mask,
            empty_sky_mask,
            empty_block_mask,
            sky,
            block,
        })
    }

    /// Apply to per-section light vectors of length `n` (sections + 2).
    #[allow(clippy::vec_box)]
    /// Whether this update sets or clears light entry `i` (sky or block).
    pub fn touches(&self, i: usize) -> bool {
        bit(&self.sky_mask, i)
            || bit(&self.empty_sky_mask, i)
            || bit(&self.block_mask, i)
            || bit(&self.empty_block_mask, i)
    }

    pub fn apply(self, sky: &mut [LightArray], block: &mut [LightArray]) -> Result<()> {
        // The boxes move into the per-section slots as they are.
        #[allow(clippy::vec_box)]
        fn one(
            mask: &[u64],
            empty: &[u64],
            arrays: Vec<Box<[u8; LIGHT_BYTES]>>,
            out: &mut [LightArray],
        ) -> Result<()> {
            let mut it = arrays.into_iter();
            for (i, slot) in out.iter_mut().enumerate() {
                if bit(mask, i) {
                    *slot = Some(it.next().ok_or_else(|| {
                        ProtoError::Malformed("light mask/array mismatch".into())
                    })?);
                } else if bit(empty, i) {
                    *slot = None;
                }
            }
            if it.next().is_some() {
                return Err(ProtoError::Malformed(
                    "more light arrays than mask bits".into(),
                ));
            }
            Ok(())
        }
        one(&self.sky_mask, &self.empty_sky_mask, self.sky, sky)?;
        one(&self.block_mask, &self.empty_block_mask, self.block, block)
    }
}

impl Chunk {
    /// Parse a full packet body (including the leading chunk x/z).
    pub fn parse(body: &[u8], shape: WorldShape) -> Result<Chunk> {
        let mut r = Reader::new(body);
        let x = r.i32()?;
        let z = r.i32()?;
        let heightmaps = nbt::read_network(&mut r)?;
        let data = r.byte_array(1 << 21)?;
        let mut sr = Reader::new(data);
        let block_bits = registry::direct_bits();
        let mut sections = Vec::with_capacity(shape.sections());
        for _ in 0..shape.sections() {
            let block_count = sr.i16()?;
            let blocks = PalettedContainer::read(&mut sr, Kind::Blocks, block_bits)?;
            let biomes = PalettedContainer::read(&mut sr, Kind::Biomes, shape.biome_bits)?;
            sections.push(Section {
                block_count,
                blocks,
                biomes,
            });
        }
        // Vanilla pads the section buffer; anything left must be zeros.
        if sr.rest().iter().any(|&b| b != 0) {
            return Err(ProtoError::Malformed("trailing section data".into()));
        }
        let n = r.len("block entities", 1 << 16)?;
        let mut block_entities = Vec::with_capacity(n);
        for _ in 0..n {
            let xz = r.u8()?;
            let y = r.i16()?;
            let kind = r.varint()?;
            let data = nbt::read_network(&mut r)?;
            block_entities.push(BlockEntity {
                x: xz >> 4,
                y,
                z: xz & 15,
                kind,
                data,
            });
        }
        let mut sky_light = vec![None; shape.sections() + 2];
        let mut block_light = vec![None; shape.sections() + 2];
        LightData::read(&mut r)?.apply(&mut sky_light, &mut block_light)?;
        r.expect_end("chunk data")?;
        let mut c = Chunk {
            x,
            z,
            shape,
            sections,
            heightmaps,
            block_entities,
            sky_light,
            block_light,
            motion_blocking: Vec::new(),
        };
        c.motion_blocking = (0..256)
            .map(|i| c.scan_motion_blocking(i & 15, i >> 4, c.shape.min_y + c.shape.height - 1))
            .collect();
        Ok(c)
    }

    fn section_index(&self, y: i32) -> Option<usize> {
        let rel = y - self.shape.min_y;
        (rel >= 0 && rel < self.shape.height).then_some((rel >> 4) as usize)
    }

    /// Block at chunk-local x/z (0..16) and absolute y. Outside the world is air.
    pub fn block(&self, x: usize, y: i32, z: usize) -> BlockState {
        match self.section_index(y) {
            Some(s) => {
                let i = ((y - self.shape.min_y) as usize & 15) << 8 | z << 4 | x;
                BlockState(self.sections[s].blocks.get(i) as u16)
            }
            None => BlockState::AIR,
        }
    }

    /// The y above the highest motion-blocking block at or below `from`.
    fn scan_motion_blocking(&self, x: usize, z: usize, from: i32) -> i32 {
        let mut y = from;
        while y >= self.shape.min_y {
            match self.section_index(y) {
                Some(s) if self.sections[s].block_count == 0 => {
                    // Skip down to the top of the section below.
                    y = ((y - self.shape.min_y) & !15) + self.shape.min_y - 1;
                    continue;
                }
                _ => {}
            }
            if blocks_rain(self.block(x, y, z)) {
                return y + 1;
            }
            y -= 1;
        }
        self.shape.min_y
    }

    pub fn set_block(&mut self, x: usize, y: i32, z: usize, state: BlockState) {
        // LevelChunk.setBlockState: a different block drops the old block entity, and blocks
        // with one get a fresh, empty one (the server sends its data separately if needed).
        let old = self.block(x, y, z);
        if old.block_id() != state.block_id() {
            let (bx, by, bz) = (x as u8, y as i16, z as u8);
            if has_block_entity(old) {
                self.block_entities
                    .retain(|b| (b.x, b.y, b.z) != (bx, by, bz));
            }
            if has_block_entity(state) {
                self.block_entities.push(BlockEntity {
                    x: bx,
                    y: by,
                    z: bz,
                    kind: -1,
                    data: None,
                });
            }
        }
        if !self.motion_blocking.is_empty() {
            let i = z * 16 + x;
            let h = self.motion_blocking[i];
            if blocks_rain(state) && y >= h {
                self.motion_blocking[i] = y + 1;
            } else if !blocks_rain(state) && y == h - 1 {
                self.set_block_raw(x, y, z, state);
                self.motion_blocking[i] = self.scan_motion_blocking(x, z, y - 1);
                return;
            }
        }
        self.set_block_raw(x, y, z, state);
    }

    fn set_block_raw(&mut self, x: usize, y: i32, z: usize, state: BlockState) {
        if let Some(s) = self.section_index(y) {
            let i = ((y - self.shape.min_y) as usize & 15) << 8 | z << 4 | x;
            let sec = &mut self.sections[s];
            let was_air = BlockState(sec.blocks.get(i) as u16).is_air();
            sec.blocks.set(i, state.0 as u32);
            match (was_air, state.is_air()) {
                (true, false) => sec.block_count += 1,
                (false, true) => sec.block_count -= 1,
                _ => {}
            }
        }
    }

    /// Biome id at chunk-local block coordinates (biomes are stored per 4x4x4 cell).
    pub fn biome(&self, x: usize, y: i32, z: usize) -> u32 {
        match self.section_index(y) {
            Some(s) => {
                let ly = ((y - self.shape.min_y) as usize & 15) >> 2;
                self.sections[s]
                    .biomes
                    .get(ly << 4 | (z >> 2) << 2 | (x >> 2))
            }
            None => 0,
        }
    }

    /// Sky light 0..15 at local coordinates. Like vanilla, a section without data takes the
    /// bottom layer of the nearest section above that has data, or full sky (15) if none does.
    pub fn sky_light(&self, x: usize, y: i32, z: usize) -> u8 {
        let rel = y - self.shape.min_y + 16;
        if rel < 0 {
            return 0;
        }
        let s = (rel >> 4) as usize;
        if self.sky_light.get(s).is_some_and(|a| a.is_some()) {
            return light_at(&self.sky_light, self.shape, x, y, z);
        }
        for above in s + 1..self.sky_light.len() {
            if let Some(a) = &self.sky_light[above] {
                let i = z << 4 | x;
                return (a[i >> 1] >> ((i & 1) * 4)) & 15;
            }
        }
        15
    }

    /// Block light 0..15; missing data is dark.
    pub fn block_light(&self, x: usize, y: i32, z: usize) -> u8 {
        light_at(&self.block_light, self.shape, x, y, z)
    }

    /// Approximate heap use.
    pub fn heap_bytes(&self) -> usize {
        let sections: usize = self
            .sections
            .iter()
            .map(|s| s.blocks.heap_bytes() + s.biomes.heap_bytes())
            .sum();
        let light = self
            .sky_light
            .iter()
            .chain(&self.block_light)
            .filter(|l| l.is_some())
            .count()
            * LIGHT_BYTES;
        sections
            + light
            + self.sections.capacity() * std::mem::size_of::<Section>()
            + self.block_entities.len() * 64
    }
}

fn light_at(arrays: &[LightArray], shape: WorldShape, x: usize, y: i32, z: usize) -> u8 {
    // Index 0 is the section below the world.
    let rel = y - shape.min_y + 16;
    if rel < 0 {
        return 0;
    }
    let s = (rel >> 4) as usize;
    match arrays.get(s).and_then(|a| a.as_ref()) {
        Some(a) => {
            let i = ((rel as usize & 15) << 8) | z << 4 | x;
            (a[i >> 1] >> ((i & 1) * 4)) & 15
        }
        None => 0,
    }
}
