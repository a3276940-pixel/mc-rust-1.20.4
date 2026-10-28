//! Vanilla 1.20.4 player movement on the client: collision against block voxel shapes,
//! stepping, friction, fluids and climbing, and the position packets vanilla sends.
//! Pure computation over a [`collision::Level`]; no networking or rendering.

// Per-axis loops index several arrays at once, mirroring vanilla's x/y/z code.
#![allow(clippy::needless_range_loop)]

pub mod clip;
pub mod collision;
pub mod mth;
pub mod player;

pub use collision::{Aabb, Level};
pub use player::{Abilities, Input, Outgoing, Player, Pose};
