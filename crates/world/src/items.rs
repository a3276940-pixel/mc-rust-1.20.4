//! The 1.20.4 item and entity type registries (names by network id), generated from the data
//! generator report by `examples/gen_names.rs`.

#[path = "entity_sizes_generated.rs"]
mod entity_sizes;
#[path = "entity_types_generated.rs"]
mod entity_types;
#[path = "items_generated.rs"]
mod generated;

/// An item's registry name without the namespace, e.g. "diamond_sword".
pub fn item_name(id: i32) -> Option<&'static str> {
    usize::try_from(id)
        .ok()
        .and_then(|i| generated::ITEMS.get(i))
        .copied()
}

pub fn item_count() -> usize {
    generated::ITEMS.len()
}

/// An entity type's registry name, e.g. "zombie" (from the `minecraft:entity_type` registry).
pub fn entity_type_name(id: i32) -> Option<&'static str> {
    usize::try_from(id)
        .ok()
        .and_then(|i| entity_types::ENTITY_TYPES.get(i))
        .copied()
}

/// An entity type's (width, height) in blocks (`EntityType.getDimensions`).
pub fn entity_size(name: &str) -> Option<(f32, f32)> {
    entity_sizes::ENTITY_SIZES
        .iter()
        .find(|e| e.0 == name)
        .map(|e| (e.1, e.2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entity_sizes() {
        assert_eq!(entity_size("cow"), Some((0.9, 1.4)));
        assert_eq!(entity_size("player"), Some((0.6, 1.8)));
        assert_eq!(entity_size("boat"), Some((1.375, 0.5625)));
        // Every registered entity type has a size.
        for id in 0.. {
            let Some(name) = entity_type_name(id) else {
                break;
            };
            assert!(entity_size(name).is_some(), "{name}");
        }
    }

    #[test]
    fn known_ids() {
        assert_eq!(item_count(), 1312);
        assert_eq!(item_name(0), Some("air"));
        assert_eq!(item_name(1), Some("stone"));
        assert_eq!(item_name(-1), None);
        assert_eq!(item_name(1312), None);
        assert_eq!(entity_type_name(0), Some("allay"));
        assert!((0..126).filter_map(entity_type_name).any(|n| n == "zombie"));
    }
}
