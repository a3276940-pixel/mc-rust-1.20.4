//! Minecraft: Java Edition 1.20.4 (protocol 765) wire protocol.
//!
//! Layers, bottom-up: `codec` (primitive types) → `nbt`/`json`/`text` → `crypto` →
//! `frame` (length/compression/encryption) → `packets` (per-state definitions).
//! No I/O policy lives here; the `mc-client` crate drives connections.

pub mod codec;
pub mod crypto;
pub mod frame;
pub mod json;
pub mod nbt;
pub mod packets;
pub mod text;

pub const PROTOCOL_VERSION: i32 = 765;
pub const GAME_VERSION: &str = "1.20.4";

pub use codec::{ProtoError, Reader, Writer};
pub use frame::{FrameReader, FrameWriter, RawPacket};
pub use packets::Packet;
