//! Configuration state (added in 1.20.2). Ids are for 1.20.3/1.20.4.

use super::{
    empty_packet, packet_enum, scalar_packet, wrapper_packet, ClientInformation, Packet,
    PluginMessage,
};
use crate::codec::{Reader, Result, Writer};
use crate::nbt::{self, Nbt};

fn read_nbt(r: &mut Reader) -> Result<Option<Nbt>> {
    nbt::read_network(r)
}

fn write_nbt(w: &mut Writer, v: Option<&Nbt>) {
    nbt::write_network(&mut w.buf, v)
}

// ---- Clientbound ----

wrapper_packet!(CPluginMessage(PluginMessage), 0x00);

#[derive(Debug, Clone, PartialEq)]
pub struct Disconnect {
    pub reason: Option<Nbt>,
}

impl Packet for Disconnect {
    const ID: i32 = 0x01;
    fn encode(&self, w: &mut Writer) {
        write_nbt(w, self.reason.as_ref());
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(Disconnect {
            reason: read_nbt(r)?,
        })
    }
}

empty_packet!(FinishConfiguration, 0x02);
scalar_packet!(CKeepAlive(i64), 0x03, i64);
scalar_packet!(Ping(i32), 0x04, i32);

/// All synchronized registries in one compound (1.20.2-1.20.4 format).
#[derive(Debug, Clone, PartialEq)]
pub struct RegistryData {
    pub codec: Option<Nbt>,
}

impl Packet for RegistryData {
    const ID: i32 = 0x05;
    fn encode(&self, w: &mut Writer) {
        write_nbt(w, self.codec.as_ref());
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(RegistryData {
            codec: read_nbt(r)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveResourcePack {
    pub uuid: Option<u128>,
}

impl Packet for RemoveResourcePack {
    const ID: i32 = 0x06;
    fn encode(&self, w: &mut Writer) {
        w.option(self.uuid.as_ref(), |w, u| {
            w.uuid(*u);
        });
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(RemoveResourcePack {
            uuid: r.option(|r| r.uuid())?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AddResourcePack {
    pub uuid: u128,
    pub url: String,
    pub hash: String,
    pub forced: bool,
    pub prompt: Option<Nbt>,
}

impl AddResourcePack {
    pub(crate) fn encode_fields(&self, w: &mut Writer) {
        w.uuid(self.uuid)
            .string(&self.url)
            .string(&self.hash)
            .bool(self.forced)
            .bool(self.prompt.is_some());
        if let Some(p) = &self.prompt {
            write_nbt(w, Some(p));
        }
    }
    pub(crate) fn decode_fields(r: &mut Reader) -> Result<Self> {
        Ok(AddResourcePack {
            uuid: r.uuid()?,
            url: r.string(32767)?,
            hash: r.string(40)?,
            forced: r.bool()?,
            prompt: if r.bool()? { read_nbt(r)? } else { None },
        })
    }
}

wrapper_packet!(CAddResourcePack(AddResourcePack), 0x07);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeatureFlags {
    pub flags: Vec<String>,
}

impl Packet for FeatureFlags {
    const ID: i32 = 0x08;
    fn encode(&self, w: &mut Writer) {
        w.varint(self.flags.len() as i32);
        for f in &self.flags {
            w.string(f);
        }
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        let n = r.len("feature flags", 1024)?;
        Ok(FeatureFlags {
            flags: (0..n).map(|_| r.identifier()).collect::<Result<_>>()?,
        })
    }
}

/// Tags are kept as raw bytes until the world module needs them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateTags {
    pub raw: Vec<u8>,
}

impl Packet for UpdateTags {
    const ID: i32 = 0x09;
    fn encode(&self, w: &mut Writer) {
        w.bytes(&self.raw);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(UpdateTags {
            raw: r.rest().to_vec(),
        })
    }
}

packet_enum!(Clientbound {
    PluginMessage(CPluginMessage),
    Disconnect(Disconnect),
    FinishConfiguration(FinishConfiguration),
    KeepAlive(CKeepAlive),
    Ping(Ping),
    RegistryData(RegistryData),
    RemoveResourcePack(RemoveResourcePack),
    AddResourcePack(CAddResourcePack),
    FeatureFlags(FeatureFlags),
    UpdateTags(UpdateTags),
});

// ---- Serverbound ----

wrapper_packet!(SClientInformation(ClientInformation), 0x00);
wrapper_packet!(SPluginMessage(PluginMessage), 0x01);
empty_packet!(FinishConfigurationAck, 0x02);
scalar_packet!(SKeepAlive(i64), 0x03, i64);
scalar_packet!(Pong(i32), 0x04, i32);

pub const PACK_SUCCESS: i32 = 0;
pub const PACK_DECLINED: i32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourcePackResponse {
    pub uuid: u128,
    pub result: i32,
}

impl ResourcePackResponse {
    pub(crate) fn encode_fields(&self, w: &mut Writer) {
        w.uuid(self.uuid).varint(self.result);
    }
    pub(crate) fn decode_fields(r: &mut Reader) -> Result<Self> {
        Ok(ResourcePackResponse {
            uuid: r.uuid()?,
            result: r.varint()?,
        })
    }
}

wrapper_packet!(SResourcePackResponse(ResourcePackResponse), 0x05);

packet_enum!(
    /// Used by the in-process test server.
    Serverbound {
        ClientInformation(SClientInformation),
        PluginMessage(SPluginMessage),
        FinishConfigurationAck(FinishConfigurationAck),
        KeepAlive(SKeepAlive),
        Pong(Pong),
        ResourcePackResponse(SResourcePackResponse),
    }
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::round_trip;

    #[test]
    fn round_trips() {
        round_trip(CPluginMessage(PluginMessage::brand("vanilla")));
        round_trip(Disconnect {
            reason: Some(Nbt::String("kicked".into())),
        });
        round_trip(FinishConfiguration);
        round_trip(CKeepAlive(i64::MAX));
        round_trip(Ping(-1));
        round_trip(RegistryData {
            codec: Some(Nbt::Compound(vec![(
                "minecraft:dimension_type".into(),
                Nbt::Compound(vec![]),
            )])),
        });
        round_trip(RemoveResourcePack { uuid: None });
        round_trip(RemoveResourcePack { uuid: Some(99) });
        round_trip(CAddResourcePack(AddResourcePack {
            uuid: 1,
            url: "https://example.invalid/p.zip".into(),
            hash: "0".repeat(40),
            forced: true,
            prompt: Some(Nbt::String("please".into())),
        }));
        round_trip(FeatureFlags {
            flags: vec!["minecraft:vanilla".into()],
        });
        round_trip(UpdateTags { raw: vec![0] });
        round_trip(SClientInformation(ClientInformation::default()));
        round_trip(SPluginMessage(PluginMessage::brand("rust")));
        round_trip(FinishConfigurationAck);
        round_trip(SKeepAlive(3));
        round_trip(Pong(4));
        round_trip(SResourcePackResponse(ResourcePackResponse {
            uuid: 7,
            result: PACK_DECLINED,
        }));
    }
}
