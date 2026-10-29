//! Packet definitions for protocol 765, one module per connection state.
//! Only the packets needed to join and stay connected are decoded; everything else
//! surfaces as `Unknown` with its id and length so callers can log it.

pub mod config;
pub mod handshake;
pub mod login;
pub mod play;
pub mod status;

use crate::codec::{Reader, Result, Writer};

pub trait Packet: Sized {
    const ID: i32;
    fn encode(&self, w: &mut Writer);
    fn decode(r: &mut Reader) -> Result<Self>;

    fn to_body(&self) -> Vec<u8> {
        let mut w = Writer::new();
        self.encode(&mut w);
        w.into_inner()
    }

    /// Decode a full body and require it to be consumed exactly.
    fn from_body(body: &[u8]) -> Result<Self> {
        let mut r = Reader::new(body);
        let p = Self::decode(&mut r)?;
        r.expect_end(std::any::type_name::<Self>())?;
        Ok(p)
    }
}

/// Declares a state's clientbound (or serverbound) enum and its id dispatch.
macro_rules! packet_enum {
    ($(#[$m:meta])* $name:ident { $($variant:ident($ty:ty)),* $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq)]
        pub enum $name {
            $($variant($ty),)*
            /// A packet this client does not decode yet.
            Unknown { id: i32, len: usize },
        }

        impl $name {
            pub fn decode(id: i32, body: &[u8]) -> $crate::codec::Result<Self> {
                use $crate::packets::Packet;
                Ok(match id {
                    $(<$ty>::ID => $name::$variant(<$ty>::from_body(body)?),)*
                    _ => $name::Unknown { id, len: body.len() },
                })
            }
        }
    };
}
pub(crate) use packet_enum;

/// Implements `Packet` for a struct with no fields.
macro_rules! empty_packet {
    ($name:ident, $id:expr) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
        pub struct $name;
        impl $crate::packets::Packet for $name {
            const ID: i32 = $id;
            fn encode(&self, _: &mut $crate::codec::Writer) {}
            fn decode(_: &mut $crate::codec::Reader) -> $crate::codec::Result<Self> {
                Ok($name)
            }
        }
    };
}
pub(crate) use empty_packet;

/// Implements `Packet` for a single-field tuple struct with a primitive reader/writer.
macro_rules! scalar_packet {
    ($name:ident($ty:ty), $id:expr, $method:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Default)]
        pub struct $name(pub $ty);
        impl $crate::packets::Packet for $name {
            const ID: i32 = $id;
            fn encode(&self, w: &mut $crate::codec::Writer) {
                w.$method(self.0);
            }
            fn decode(r: &mut $crate::codec::Reader) -> $crate::codec::Result<Self> {
                Ok($name(r.$method()?))
            }
        }
    };
}
pub(crate) use scalar_packet;

/// Settings the client reports in both configuration and play states.
#[derive(Debug, Clone, PartialEq)]
pub struct ClientInformation {
    pub locale: String,
    pub view_distance: i8,
    /// 0 enabled, 1 commands only, 2 hidden.
    pub chat_mode: i32,
    pub chat_colors: bool,
    pub skin_parts: u8,
    /// 0 left, 1 right.
    pub main_hand: i32,
    pub text_filtering: bool,
    pub allow_listing: bool,
}

impl Default for ClientInformation {
    fn default() -> Self {
        ClientInformation {
            locale: "en_us".into(),
            view_distance: 8,
            chat_mode: 0,
            chat_colors: true,
            skin_parts: 0x7F,
            main_hand: 1,
            text_filtering: false,
            allow_listing: true,
        }
    }
}

impl ClientInformation {
    fn encode_fields(&self, w: &mut Writer) {
        w.string(&self.locale)
            .i8(self.view_distance)
            .varint(self.chat_mode)
            .bool(self.chat_colors)
            .u8(self.skin_parts)
            .varint(self.main_hand)
            .bool(self.text_filtering)
            .bool(self.allow_listing);
    }

    fn decode_fields(r: &mut Reader) -> Result<Self> {
        Ok(ClientInformation {
            locale: r.string(16)?,
            view_distance: r.i8()?,
            chat_mode: r.varint()?,
            chat_colors: r.bool()?,
            skin_parts: r.u8()?,
            main_hand: r.varint()?,
            text_filtering: r.bool()?,
            allow_listing: r.bool()?,
        })
    }
}

/// Custom payload ("plugin message") shared by configuration and play.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginMessage {
    pub channel: String,
    pub data: Vec<u8>,
}

impl PluginMessage {
    fn encode_fields(&self, w: &mut Writer) {
        w.string(&self.channel).bytes(&self.data);
    }

    fn decode_fields(r: &mut Reader) -> Result<Self> {
        let channel = r.identifier()?;
        let data = r.rest();
        if data.len() > 1 << 20 {
            return Err(crate::codec::ProtoError::TooLarge(
                "plugin message",
                data.len(),
            ));
        }
        Ok(PluginMessage {
            channel,
            data: data.to_vec(),
        })
    }

    /// `minecraft:brand` payload: a single protocol string.
    pub fn brand(name: &str) -> Self {
        let mut w = Writer::new();
        w.string(name);
        PluginMessage {
            channel: "minecraft:brand".into(),
            data: w.into_inner(),
        }
    }
}

/// Defines a packet struct wrapping `ClientInformation` or `PluginMessage` with a given id.
macro_rules! wrapper_packet {
    ($name:ident($inner:ty), $id:expr) => {
        #[derive(Debug, Clone, PartialEq)]
        pub struct $name(pub $inner);
        impl $crate::packets::Packet for $name {
            const ID: i32 = $id;
            fn encode(&self, w: &mut $crate::codec::Writer) {
                self.0.encode_fields(w)
            }
            fn decode(r: &mut $crate::codec::Reader) -> $crate::codec::Result<Self> {
                Ok($name(<$inner>::decode_fields(r)?))
            }
        }
    };
}
pub(crate) use wrapper_packet;

#[cfg(test)]
pub(crate) fn round_trip<P: Packet + PartialEq + std::fmt::Debug>(p: P) {
    let body = p.to_body();
    let back =
        P::from_body(&body).unwrap_or_else(|e| panic!("{}: {e}", std::any::type_name::<P>()));
    assert_eq!(back, p);
}
