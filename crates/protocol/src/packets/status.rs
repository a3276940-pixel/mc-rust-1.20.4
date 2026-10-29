use super::{empty_packet, packet_enum, scalar_packet, Packet};
use crate::codec::{Reader, Result, Writer};

// Serverbound
empty_packet!(StatusRequest, 0x00);
scalar_packet!(PingRequest(i64), 0x01, i64);

// Clientbound
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusResponse {
    pub json: String,
}

impl Packet for StatusResponse {
    const ID: i32 = 0x00;
    fn encode(&self, w: &mut Writer) {
        w.string(&self.json);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(StatusResponse {
            json: r.string(32767)?,
        })
    }
}

scalar_packet!(PongResponse(i64), 0x01, i64);

packet_enum!(Clientbound { StatusResponse(StatusResponse), PongResponse(PongResponse) });

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::round_trip;

    #[test]
    fn round_trips() {
        round_trip(StatusRequest);
        round_trip(PingRequest(-123456789));
        round_trip(StatusResponse {
            json: r#"{"version":{"name":"1.20.4","protocol":765}}"#.into(),
        });
        round_trip(PongResponse(42));
    }
}
