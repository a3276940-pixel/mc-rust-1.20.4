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
    /// Chat types by network id: (translation key, parameter names like "sender"/"content").
    pub chat_types: Vec<(String, Vec<String>)>,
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
        let mut chat: Vec<(i64, (String, Vec<String>))> = entries(codec, "minecraft:chat_type")
            .filter_map(|(_, id, el)| {
                let decoration = el?.get("chat")?;
                let key = decoration.get("translation_key")?.as_str()?.to_owned();
                let params = decoration
                    .get("parameters")
                    .and_then(Nbt::as_list)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|p| p.as_str().map(str::to_owned))
                    .collect();
                Some((id, (key, params)))
            })
            .collect();
        chat.sort_by_key(|(id, _)| *id);
        info.chat_types = chat.into_iter().map(|(_, c)| c).collect();
        info
    }

    /// Lay out a player chat message using its chat type, e.g. `chat.type.text` with
    /// [sender, content]. Returns (translation key, ordered arguments).
    pub fn chat_args(&self, chat_type: i32, sender: &str, content: &str, target: Option<&str>) -> (String, Vec<String>) {
        let (key, params) = self
            .chat_types
            .get(chat_type.max(0) as usize)
            .cloned()
            .unwrap_or_else(|| ("chat.type.text".into(), vec!["sender".into(), "content".into()]));
        let args = params
            .iter()
            .map(|p| match p.as_str() {
                "sender" => sender.to_owned(),
                "target" => target.unwrap_or("").to_owned(),
                _ => content.to_owned(),
            })
            .collect();
        (key, args)
    }

    pub fn shape(&self, dimension_type: &str) -> Option<WorldShape> {
        let &(min_y, height) = self.dimension_types.get(dimension_type)?;
        let n = self.biomes.len().max(1) as u32;
        let biome_bits = (32 - (n - 1).leading_zeros()).max(1) as u8;
        Some(WorldShape { min_y, height, biome_bits })
    }
}
