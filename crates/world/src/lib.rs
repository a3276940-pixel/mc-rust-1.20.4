//! World state: block-state registry, chunk parsing and chunk storage. No rendering or I/O.

mod blocks_generated;
pub mod chunk;
pub mod codec_info;
pub mod items;
pub mod noise;
pub mod paletted;
pub mod physics;
pub mod registry;
pub mod store;

pub use chunk::{has_block_entity, BlockEntity, Chunk, WorldShape};
pub use codec_info::{BiomeClimate, DimensionRender, RegistryInfo};
pub use registry::BlockState;
pub use store::{ChunkArea, Neighborhood, World};
