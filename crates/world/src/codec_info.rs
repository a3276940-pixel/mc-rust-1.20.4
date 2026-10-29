//! Facts the world needs from the configuration-state registry codec.

use crate::chunk::WorldShape;
use mc_protocol::nbt::Nbt;
use std::collections::HashMap;

#[derive(Debug, Clone, Default)]
pub struct RegistryInfo {
    /// Dimension type name -> (min_y, height).
    pub dimension_types: HashMap<String, (i32, i32)>,
    /// Dimension types flagged `ultrawarm` (the Nether): lava flows faster and pushes harder.
    pub ultra_warm: Vec<String>,
    /// Lighting and sky facts per dimension type name.
    pub dimension_render: HashMap<String, DimensionRender>,
    /// Biome names indexed by network id.
    pub biomes: Vec<String>,
    /// Chat types by network id: (translation key, parameter names like "sender"/"content").
    pub chat_types: Vec<(String, Vec<String>)>,
    /// Climate and colour overrides per biome network id (for grass/foliage/water tints).
    pub biome_climate: Vec<BiomeClimate>,
}

/// What a dimension type says about light and sky.
#[derive(Debug, Clone, PartialEq)]
pub struct DimensionRender {
    /// `ambient_light`: the lightmap's floor (0.1 in the Nether).
    pub ambient_light: f32,
    /// `effects`: which `DimensionSpecialEffects` the client uses.
    pub effects: String,
    /// `fixed_time`: the Nether and End never change time of day.
    pub fixed_time: Option<i64>,
    pub has_skylight: bool,
}

impl Default for DimensionRender {
    /// The overworld.
    fn default() -> Self {
        DimensionRender {
            ambient_light: 0.0,
            effects: "minecraft:overworld".into(),
            fixed_time: None,
            has_skylight: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiomeClimate {
    pub temperature: f32,
    pub downfall: f32,
    pub water_color: u32,
    pub sky_color: u32,
    pub fog_color: u32,
    pub water_fog_color: u32,
    /// `has_precipitation`: rain or snow can fall here.
    pub has_precipitation: bool,
    /// `temperature_modifier: frozen` (frozen oceans: icy patches).
    pub frozen: bool,
    pub grass_color: Option<u32>,
    pub foliage_color: Option<u32>,
    /// `grass_color_modifier`: 0 none, 1 dark_forest, 2 swamp.
    pub grass_modifier: u8,
}

impl Default for BiomeClimate {
    /// Plains.
    fn default() -> Self {
        BiomeClimate {
            temperature: 0.8,
            downfall: 0.4,
            water_color: 0x3F76E4,
            sky_color: 0x78A7FF,
            fog_color: 0xC0D8FF,
            water_fog_color: 0x050533,
            has_precipitation: true,
            frozen: false,
            grass_color: None,
            foliage_color: None,
            grass_modifier: 0,
        }
    }
}

fn climate(el: Option<&Nbt>) -> BiomeClimate {
    let mut c = BiomeClimate::default();
    let Some(el) = el else { return c };
    let f = |n: Option<&Nbt>| match n {
        Some(Nbt::Float(v)) => Some(*v),
        Some(Nbt::Double(v)) => Some(*v as f32),
        Some(other) => other.as_i64().map(|v| v as f32),
        None => None,
    };
    c.temperature = f(el.get("temperature")).unwrap_or(c.temperature);
    c.downfall = f(el.get("downfall")).unwrap_or(c.downfall);
    c.has_precipitation = el
        .get("has_precipitation")
        .and_then(Nbt::as_i64)
        .map_or(c.has_precipitation, |v| v != 0);
    c.frozen = el.get("temperature_modifier").and_then(Nbt::as_str) == Some("frozen");
    if let Some(fx) = el.get("effects") {
        let color = |k: &str| fx.get(k).and_then(Nbt::as_i64).map(|v| v as u32 & 0xFFFFFF);
        c.water_color = color("water_color").unwrap_or(c.water_color);
        c.sky_color = color("sky_color").unwrap_or(c.sky_color);
        c.fog_color = color("fog_color").unwrap_or(c.fog_color);
        c.water_fog_color = color("water_fog_color").unwrap_or(c.water_fog_color);
        c.grass_color = color("grass_color");
        c.foliage_color = color("foliage_color");
        c.grass_modifier = match fx.get("grass_color_modifier").and_then(Nbt::as_str) {
            Some("dark_forest") => 1,
            Some("swamp") => 2,
            _ => 0,
        };
    }
    c
}

fn entries<'a>(
    codec: &'a Nbt,
    registry: &str,
) -> impl Iterator<Item = (&'a str, i64, Option<&'a Nbt>)> {
    codec
        .get(registry)
        .and_then(|r| r.get("value"))
        .and_then(Nbt::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(|e| {
            Some((
                e.get("name")?.as_str()?,
                e.get("id")?.as_i64()?,
                e.get("element"),
            ))
        })
}

impl RegistryInfo {
    pub fn from_codec(codec: &Nbt) -> Self {
        let mut info = RegistryInfo::default();
        for (name, _, el) in entries(codec, "minecraft:dimension_type") {
            let get = |k| el.and_then(|e| e.get(k)).and_then(Nbt::as_i64);
            if let (Some(min_y), Some(height)) = (get("min_y"), get("height")) {
                info.dimension_types
                    .insert(name.to_owned(), (min_y as i32, height as i32));
            }
            if get("ultrawarm") == Some(1) {
                info.ultra_warm.push(name.to_owned());
            }
            let ambient = match el.and_then(|e| e.get("ambient_light")) {
                Some(Nbt::Float(v)) => *v,
                Some(Nbt::Double(v)) => *v as f32,
                _ => 0.0,
            };
            let effects = el
                .and_then(|e| e.get("effects"))
                .and_then(Nbt::as_str)
                .unwrap_or("minecraft:overworld")
                .to_owned();
            info.dimension_render.insert(
                name.to_owned(),
                DimensionRender {
                    ambient_light: ambient,
                    effects,
                    fixed_time: get("fixed_time"),
                    has_skylight: get("has_skylight") != Some(0),
                },
            );
        }
        let mut biomes: Vec<(i64, &str, BiomeClimate)> = entries(codec, "minecraft:worldgen/biome")
            .map(|(n, id, el)| (id, n, climate(el)))
            .collect();
        biomes.sort_by_key(|b| b.0);
        info.biome_climate = biomes.iter().map(|b| b.2).collect();
        info.biomes = biomes.into_iter().map(|(_, n, _)| n.to_owned()).collect();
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
    pub fn chat_args(
        &self,
        chat_type: i32,
        sender: &str,
        content: &str,
        target: Option<&str>,
    ) -> (String, Vec<String>) {
        let (key, params) = self
            .chat_types
            .get(chat_type.max(0) as usize)
            .cloned()
            .unwrap_or_else(|| {
                (
                    "chat.type.text".into(),
                    vec!["sender".into(), "content".into()],
                )
            });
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
        Some(WorldShape {
            min_y,
            height,
            biome_bits,
        })
    }
}
