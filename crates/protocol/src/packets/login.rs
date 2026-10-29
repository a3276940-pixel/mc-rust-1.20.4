use super::{empty_packet, packet_enum, scalar_packet, Packet};
use crate::codec::{Reader, Result, Writer};

// ---- Serverbound ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginStart {
    pub name: String,
    pub uuid: u128,
}

impl Packet for LoginStart {
    const ID: i32 = 0x00;
    fn encode(&self, w: &mut Writer) {
        w.string(&self.name).uuid(self.uuid);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(LoginStart {
            name: r.string(16)?,
            uuid: r.uuid()?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptionResponse {
    /// RSA-encrypted shared secret.
    pub shared_secret: Vec<u8>,
    /// RSA-encrypted verify token.
    pub verify_token: Vec<u8>,
}

impl Packet for EncryptionResponse {
    const ID: i32 = 0x01;
    fn encode(&self, w: &mut Writer) {
        w.byte_array(&self.shared_secret)
            .byte_array(&self.verify_token);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(EncryptionResponse {
            shared_secret: r.byte_array(1024)?.to_vec(),
            verify_token: r.byte_array(1024)?.to_vec(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginPluginResponse {
    pub message_id: i32,
    /// `None` = "not understood".
    pub data: Option<Vec<u8>>,
}

impl Packet for LoginPluginResponse {
    const ID: i32 = 0x02;
    fn encode(&self, w: &mut Writer) {
        w.varint(self.message_id).bool(self.data.is_some());
        if let Some(d) = &self.data {
            w.bytes(d);
        }
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        let message_id = r.varint()?;
        let data = if r.bool()? {
            Some(r.rest().to_vec())
        } else {
            None
        };
        Ok(LoginPluginResponse { message_id, data })
    }
}

empty_packet!(LoginAcknowledged, 0x03);

// ---- Clientbound ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginDisconnect {
    /// JSON text component (login state still uses JSON in 1.20.4).
    pub reason: String,
}

impl Packet for LoginDisconnect {
    const ID: i32 = 0x00;
    fn encode(&self, w: &mut Writer) {
        w.string(&self.reason);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(LoginDisconnect {
            reason: r.string(262144)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptionRequest {
    /// Empty on vanilla servers; still part of the hash.
    pub server_id: String,
    pub public_key: Vec<u8>,
    pub verify_token: Vec<u8>,
}

impl Packet for EncryptionRequest {
    const ID: i32 = 0x01;
    fn encode(&self, w: &mut Writer) {
        w.string(&self.server_id)
            .byte_array(&self.public_key)
            .byte_array(&self.verify_token);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(EncryptionRequest {
            server_id: r.string(20)?,
            public_key: r.byte_array(4096)?.to_vec(),
            verify_token: r.byte_array(1024)?.to_vec(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    pub name: String,
    pub value: String,
    pub signature: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginSuccess {
    pub uuid: u128,
    pub username: String,
    pub properties: Vec<Property>,
}

impl Packet for LoginSuccess {
    const ID: i32 = 0x02;
    fn encode(&self, w: &mut Writer) {
        w.uuid(self.uuid)
            .string(&self.username)
            .varint(self.properties.len() as i32);
        for p in &self.properties {
            w.string(&p.name)
                .string(&p.value)
                .option(p.signature.as_ref(), |w, s| {
                    w.string(s);
                });
        }
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        let uuid = r.uuid()?;
        let username = r.string(16)?;
        let n = r.len("properties", 64)?;
        let mut properties = Vec::with_capacity(n);
        for _ in 0..n {
            properties.push(Property {
                name: r.string(64)?,
                value: r.string(32767)?,
                signature: r.option(|r| r.string(1024))?,
            });
        }
        Ok(LoginSuccess {
            uuid,
            username,
            properties,
        })
    }
}

scalar_packet!(SetCompression(i32), 0x03, varint);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginPluginRequest {
    pub message_id: i32,
    pub channel: String,
    pub data: Vec<u8>,
}

impl Packet for LoginPluginRequest {
    const ID: i32 = 0x04;
    fn encode(&self, w: &mut Writer) {
        w.varint(self.message_id)
            .string(&self.channel)
            .bytes(&self.data);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(LoginPluginRequest {
            message_id: r.varint()?,
            channel: r.identifier()?,
            data: r.rest().to_vec(),
        })
    }
}

packet_enum!(Clientbound {
    Disconnect(LoginDisconnect),
    EncryptionRequest(EncryptionRequest),
    LoginSuccess(LoginSuccess),
    SetCompression(SetCompression),
    PluginRequest(LoginPluginRequest),
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::round_trip;

    #[test]
    fn round_trips() {
        round_trip(LoginStart {
            name: "Steve".into(),
            uuid: 0x0123_4567_89ab_cdef_0123_4567_89ab_cdef,
        });
        round_trip(EncryptionResponse {
            shared_secret: vec![1; 128],
            verify_token: vec![2; 128],
        });
        round_trip(LoginPluginResponse {
            message_id: 7,
            data: None,
        });
        round_trip(LoginPluginResponse {
            message_id: 8,
            data: Some(vec![1, 2, 3]),
        });
        round_trip(LoginAcknowledged);
        round_trip(LoginDisconnect {
            reason: r#"{"text":"bye"}"#.into(),
        });
        round_trip(EncryptionRequest {
            server_id: "".into(),
            public_key: vec![0x30; 162],
            verify_token: vec![9; 4],
        });
        round_trip(LoginSuccess {
            uuid: 5,
            username: "Alex".into(),
            properties: vec![
                Property {
                    name: "textures".into(),
                    value: "e30=".into(),
                    signature: Some("sig".into()),
                },
                Property {
                    name: "x".into(),
                    value: "y".into(),
                    signature: None,
                },
            ],
        });
        round_trip(SetCompression(256));
        round_trip(LoginPluginRequest {
            message_id: 1,
            channel: "velocity:player_info".into(),
            data: vec![1],
        });
    }

    #[test]
    fn dispatch_and_unknown() {
        let body = SetCompression(-1).to_body();
        assert_eq!(
            Clientbound::decode(0x03, &body).unwrap(),
            Clientbound::SetCompression(SetCompression(-1))
        );
        assert_eq!(
            Clientbound::decode(0x55, &[1, 2, 3]).unwrap(),
            Clientbound::Unknown { id: 0x55, len: 3 }
        );
        // Trailing junk on a known packet is reported, not ignored.
        assert!(Clientbound::decode(0x03, &[0x01, 0xFF]).is_err());
    }
}
