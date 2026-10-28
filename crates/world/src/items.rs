//! The 1.20.4 item registry (names by network id), generated from the data generator report
//! by `examples/gen_items.rs`.

#[path = "items_generated.rs"]
mod generated;

/// An item's registry name without the namespace, e.g. "diamond_sword".
pub fn item_name(id: i32) -> Option<&'static str> {
    usize::try_from(id).ok().and_then(|i| generated::ITEMS.get(i)).copied()
}

pub fn item_count() -> usize {
    generated::ITEMS.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_ids() {
        assert_eq!(item_count(), 1312);
        assert_eq!(item_name(0), Some("air"));
        assert_eq!(item_name(1), Some("stone"));
        assert_eq!(item_name(-1), None);
        assert_eq!(item_name(1312), None);
    }
}
