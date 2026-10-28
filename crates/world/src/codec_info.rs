//! Facts the world needs from the configuration-state registry codec.

use crate::chunk::WorldShape;
use mc_protocol::nbt::Nbt;
use std::collections::HashMap;

#[derive(Debug, Clone, Default)]
pub struct RegistryInfo {
    /// Dimension type name -> (min_y, height).
    pub dimension_types: HashMap<String, (i32, i32)>,
    /// Biome names indexed by network id.
    pub biomes: Vec<String>,
}

fn entries<'a>(codec: &'a Nbt, registry: &str) -> impl Iterator<Item = (&'a str, i64, Option<&'a Nbt>)> {
    codec
        .get(registry)
        .and_then(|r| r.get("value"))
        .and_then(Nbt::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(|e| Some((e.get("name")?.as_str()?, e.get("id")?.as_i64()?, e.get("element"))))
}

impl RegistryInfo {
    pub fn from_codec(codec: &Nbt) -> Self {
        let mut info = RegistryInfo::default();
        for (name, _, el) in entries(codec, "minecraft:dimension_type") {
            let get = |k| el.and_then(|e| e.get(k)).and_then(Nbt::as_i64);
            if let (Some(min_y), Some(height)) = (get("min_y"), get("height")) {
                info.dimension_types.insert(name.to_owned(), (min_y as i32, height as i32));
            }
        }
        let mut biomes: Vec<(i64, &str)> = entries(codec, "minecraft:worldgen/biome").map(|(n, id, _)| (id, n)).collect();
        biomes.sort();
        info.biomes = biomes.into_iter().map(|(_, n)| n.to_owned()).collect();
        info
    }

    pub fn shape(&self, dimension_type: &str) -> Option<WorldShape> {
        let &(min_y, height) = self.dimension_types.get(dimension_type)?;
        let n = self.biomes.len().max(1) as u32;
        let biome_bits = (32 - (n - 1).leading_zeros()).max(1) as u8;
        Some(WorldShape { min_y, height, biome_bits })
    }
}
