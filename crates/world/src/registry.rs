//! Block-state registry for 1.20.4, generated from the data generator report.
//!
//! State ids are contiguous per block, numbered as a mixed-radix counter over the block's
//! properties (last property fastest). A whole registry is therefore one row per block.

use crate::blocks_generated::{BLOCKS, PROPS, STATE_COUNT};
use std::fmt;

pub struct PropDef {
    pub name: &'static str,
    pub values: &'static [&'static str],
}

pub struct BlockDef {
    /// Without the `minecraft:` namespace.
    pub name: &'static str,
    pub first_state: u32,
    pub default_state: u32,
    /// Indices into `PROPS`, in state-numbering order.
    pub props: &'static [u16],
}

impl BlockDef {
    pub fn state_count(&self) -> u32 {
        self.props
            .iter()
            .map(|&p| PROPS[p as usize].values.len() as u32)
            .product()
    }

    pub fn properties(&self) -> impl Iterator<Item = &'static PropDef> + '_ {
        self.props.iter().map(|&p| &PROPS[p as usize])
    }
}

/// Number of block states; the direct palette uses ceil(log2(this)) bits (15 for 1.20.4).
pub const fn state_count() -> u32 {
    STATE_COUNT
}

pub fn direct_bits() -> u8 {
    (32 - (STATE_COUNT - 1).leading_zeros()) as u8
}

pub fn blocks() -> &'static [BlockDef] {
    &BLOCKS
}

/// A block-state id as used on the wire.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct BlockState(pub u16);

impl BlockState {
    pub const AIR: BlockState = BlockState(0);

    pub fn is_valid(self) -> bool {
        (self.0 as u32) < STATE_COUNT
    }

    /// Owning block. Invalid ids map to air so bad server data can't panic the renderer.
    pub fn block(self) -> &'static BlockDef {
        if !self.is_valid() {
            return &BLOCKS[0];
        }
        let id = self.0 as u32;
        let i = BLOCKS.partition_point(|b| b.first_state <= id) - 1;
        &BLOCKS[i]
    }

    /// Vanilla block registry id (blocks are registered in state order).
    pub fn block_id(self) -> usize {
        let id = self.0 as u32;
        if !self.is_valid() {
            return 0;
        }
        BLOCKS.partition_point(|b| b.first_state <= id) - 1
    }

    pub fn name(self) -> &'static str {
        self.block().name
    }

    pub fn is_air(self) -> bool {
        matches!(self.name(), "air" | "cave_air" | "void_air")
    }

    /// Value of a property, e.g. `get("facing") == Some("north")`.
    pub fn get(self, prop: &str) -> Option<&'static str> {
        self.properties().find(|(n, _)| *n == prop).map(|(_, v)| v)
    }

    /// (name, value) pairs in definition order.
    pub fn properties(self) -> impl Iterator<Item = (&'static str, &'static str)> {
        let b = self.block();
        let mut offset = (self.0 as u32).saturating_sub(b.first_state);
        // Decode mixed radix from the last (fastest) property backwards.
        let mut vals: Vec<(&'static str, &'static str)> = Vec::with_capacity(b.props.len());
        for p in b.props.iter().rev() {
            let def = &PROPS[*p as usize];
            let n = def.values.len() as u32;
            vals.push((def.name, def.values[(offset % n) as usize]));
            offset /= n;
        }
        vals.reverse();
        vals.into_iter()
    }

    /// Look up by name (with or without namespace) and property values; unspecified
    /// properties take the block's default.
    pub fn from_name(name: &str, props: &[(&str, &str)]) -> Option<BlockState> {
        let name = name.strip_prefix("minecraft:").unwrap_or(name);
        let b = BLOCKS.iter().find(|b| b.name == name)?;
        let default = BlockState(b.default_state as u16);
        let mut offset = 0u32;
        for p in b.props.iter() {
            let def = &PROPS[*p as usize];
            let v = match props.iter().find(|(k, _)| *k == def.name) {
                Some((_, v)) => *v,
                None => default.get(def.name)?,
            };
            offset =
                offset * def.values.len() as u32 + def.values.iter().position(|x| *x == v)? as u32;
        }
        Some(BlockState((b.first_state + offset) as u16))
    }
}

impl fmt::Debug for BlockState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self, self.0)
    }
}

/// `minecraft:name[prop=value,...]`, the same form as commands and the F3 screen.
impl fmt::Display for BlockState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "minecraft:{}", self.name())?;
        let props: Vec<String> = self.properties().map(|(k, v)| format!("{k}={v}")).collect();
        if !props.is_empty() {
            write!(f, "[{}]", props.join(","))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ids below are from the 1.20.4 data generator report.
    #[test]
    fn known_ids() {
        assert_eq!(state_count(), 26644);
        assert_eq!(direct_bits(), 15);
        assert_eq!(BlockState(0).to_string(), "minecraft:air");
        assert_eq!(BlockState(1).to_string(), "minecraft:stone");
        assert_eq!(
            BlockState(9).to_string(),
            "minecraft:grass_block[snowy=false]"
        );
        assert_eq!(
            BlockState::from_name("grass_block", &[]),
            Some(BlockState(9))
        );
        assert_eq!(
            BlockState::from_name("minecraft:grass_block", &[("snowy", "true")]),
            Some(BlockState(8))
        );
        assert_eq!(
            BlockState(2874).to_string(),
            "minecraft:oak_stairs[facing=north,half=top,shape=straight,waterlogged=true]"
        );
        assert_eq!(BlockState(8707).get("face"), Some("floor"));
        assert_eq!(BlockState(8714).get("facing"), Some("east"));
        assert_eq!(BlockState(8714).get("powered"), Some("false"));
    }

    #[test]
    fn every_state_round_trips_through_its_name() {
        for id in 0..state_count() {
            let s = BlockState(id as u16);
            let props: Vec<(&str, &str)> = s.properties().collect();
            assert_eq!(BlockState::from_name(s.name(), &props), Some(s), "{s}");
        }
    }

    #[test]
    fn invalid_ids_are_air() {
        let bad = BlockState(u16::MAX);
        assert!(!bad.is_valid());
        assert!(bad.is_air());
        assert!(BlockState(0).is_air());
        assert!(!BlockState(1).is_air());
    }
}
