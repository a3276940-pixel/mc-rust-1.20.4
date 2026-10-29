use super::Packet;
use crate::codec::{Reader, Result, Writer};

pub const NEXT_STATUS: i32 = 1;
pub const NEXT_LOGIN: i32 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handshake {
    pub protocol_version: i32,
    pub server_address: String,
    pub server_port: u16,
    pub next_state: i32,
}

impl Packet for Handshake {
    const ID: i32 = 0x00;
    fn encode(&self, w: &mut Writer) {
        w.varint(self.protocol_version)
            .string(&self.server_address)
            .u16(self.server_port)
            .varint(self.next_state);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(Handshake {
            protocol_version: r.varint()?,
            server_address: r.string(255)?,
            server_port: r.u16()?,
            next_state: r.varint()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_bytes() {
        let h = Handshake {
            protocol_version: crate::PROTOCOL_VERSION,
            server_address: "localhost".into(),
            server_port: 25565,
            next_state: NEXT_LOGIN,
        };
        let body = h.to_body();
        assert_eq!(
            body,
            [&[0xFD, 0x05, 9][..], b"localhost", &[0x63, 0xDD, 0x02]].concat()
        );
        super::super::round_trip(h);
    }
}
