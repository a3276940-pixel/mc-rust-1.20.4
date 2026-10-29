//! Primitive wire types: VarInt/VarLong, strings, UUIDs, positions, byte arrays.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtoError {
    /// Ran out of bytes while decoding.
    Eof,
    VarIntTooLong,
    StringTooLong {
        len: usize,
        max: usize,
    },
    InvalidUtf8,
    Negative(&'static str),
    TooLarge(&'static str, usize),
    BadNbt(String),
    BadJson(String),
    Crypto(&'static str),
    Compression(String),
    /// A packet we know arrived but its body had bytes left over or was malformed.
    Malformed(String),
}

impl fmt::Display for ProtoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProtoError::Eof => write!(f, "unexpected end of packet"),
            ProtoError::VarIntTooLong => write!(f, "VarInt too long"),
            ProtoError::StringTooLong { len, max } => {
                write!(f, "string of {len} bytes exceeds max {max}")
            }
            ProtoError::InvalidUtf8 => write!(f, "invalid UTF-8"),
            ProtoError::Negative(what) => write!(f, "negative {what}"),
            ProtoError::TooLarge(what, n) => write!(f, "{what} too large ({n})"),
            ProtoError::BadNbt(s) => write!(f, "bad NBT: {s}"),
            ProtoError::BadJson(s) => write!(f, "bad JSON: {s}"),
            ProtoError::Crypto(s) => write!(f, "crypto: {s}"),
            ProtoError::Compression(s) => write!(f, "compression: {s}"),
            ProtoError::Malformed(s) => write!(f, "malformed packet: {s}"),
        }
    }
}

impl std::error::Error for ProtoError {}

pub type Result<T> = std::result::Result<T, ProtoError>;

/// Block position packed as x:26 z:26 y:12.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BlockPos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl BlockPos {
    pub fn pack(self) -> i64 {
        ((self.x as i64 & 0x3FF_FFFF) << 38)
            | ((self.z as i64 & 0x3FF_FFFF) << 12)
            | (self.y as i64 & 0xFFF)
    }

    pub fn unpack(v: i64) -> Self {
        BlockPos {
            x: (v >> 38) as i32,
            y: ((v << 52) >> 52) as i32,
            z: ((v << 26) >> 38) as i32,
        }
    }
}

/// Zero-copy reader over a packet body.
pub struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Reader { buf, pos: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.buf.len() - self.pos
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.remaining() < n {
            return Err(ProtoError::Eof);
        }
        let s = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    /// Everything left in the packet.
    pub fn rest(&mut self) -> &'a [u8] {
        let s = &self.buf[self.pos..];
        self.pos = self.buf.len();
        s
    }

    pub fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.bytes(N)?.try_into().unwrap())
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }
    pub fn i8(&mut self) -> Result<i8> {
        Ok(self.u8()? as i8)
    }
    pub fn bool(&mut self) -> Result<bool> {
        Ok(self.u8()? != 0)
    }
    pub fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.array()?))
    }
    pub fn i16(&mut self) -> Result<i16> {
        Ok(i16::from_be_bytes(self.array()?))
    }
    pub fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_be_bytes(self.array()?))
    }
    pub fn i64(&mut self) -> Result<i64> {
        Ok(i64::from_be_bytes(self.array()?))
    }
    pub fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_be_bytes(self.array()?))
    }
    pub fn f64(&mut self) -> Result<f64> {
        Ok(f64::from_be_bytes(self.array()?))
    }
    pub fn uuid(&mut self) -> Result<u128> {
        Ok(u128::from_be_bytes(self.array()?))
    }
    pub fn position_packed(&mut self) -> Result<BlockPos> {
        Ok(BlockPos::unpack(self.i64()?))
    }

    pub fn varint(&mut self) -> Result<i32> {
        let mut value: u32 = 0;
        for i in 0..5 {
            let b = self.u8()?;
            value |= ((b & 0x7F) as u32) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(value as i32);
            }
        }
        Err(ProtoError::VarIntTooLong)
    }

    pub fn varlong(&mut self) -> Result<i64> {
        let mut value: u64 = 0;
        for i in 0..10 {
            let b = self.u8()?;
            value |= ((b & 0x7F) as u64) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(value as i64);
            }
        }
        Err(ProtoError::VarIntTooLong)
    }

    /// Non-negative VarInt used as a length or count, bounded by `max`.
    pub fn len(&mut self, what: &'static str, max: usize) -> Result<usize> {
        let n = self.varint()?;
        if n < 0 {
            return Err(ProtoError::Negative(what));
        }
        let n = n as usize;
        if n > max {
            return Err(ProtoError::TooLarge(what, n));
        }
        Ok(n)
    }

    /// String with a maximum length in UTF-16 code units, as the vanilla codec enforces.
    pub fn string(&mut self, max_chars: usize) -> Result<String> {
        let max_bytes = max_chars * 3;
        let n = self.varint()?;
        if n < 0 {
            return Err(ProtoError::Negative("string length"));
        }
        let n = n as usize;
        if n > max_bytes {
            return Err(ProtoError::StringTooLong {
                len: n,
                max: max_bytes,
            });
        }
        let s = std::str::from_utf8(self.bytes(n)?).map_err(|_| ProtoError::InvalidUtf8)?;
        if s.encode_utf16().count() > max_chars {
            return Err(ProtoError::StringTooLong {
                len: n,
                max: max_chars,
            });
        }
        Ok(s.to_owned())
    }

    pub fn identifier(&mut self) -> Result<String> {
        self.string(32767)
    }

    pub fn byte_array(&mut self, max: usize) -> Result<&'a [u8]> {
        let n = self.len("byte array", max)?;
        self.bytes(n)
    }

    /// BitSet: VarInt count of longs followed by the longs.
    pub fn bitset(&mut self) -> Result<Vec<u64>> {
        let n = self.len("bitset", 1 << 16)?;
        (0..n).map(|_| Ok(self.i64()? as u64)).collect()
    }

    pub fn option<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<Option<T>> {
        if self.bool()? {
            Ok(Some(f(self)?))
        } else {
            Ok(None)
        }
    }

    pub fn expect_end(&self, packet: &str) -> Result<()> {
        if self.remaining() != 0 {
            return Err(ProtoError::Malformed(format!(
                "{packet}: {} trailing bytes",
                self.remaining()
            )));
        }
        Ok(())
    }
}

/// Packet body writer. A thin extension over `Vec<u8>`.
#[derive(Default, Debug, Clone)]
pub struct Writer {
    pub buf: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Writer { buf: Vec::new() }
    }

    pub fn into_inner(self) -> Vec<u8> {
        self.buf
    }

    pub fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.buf.extend_from_slice(b);
        self
    }
    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.buf.push(v);
        self
    }
    pub fn i8(&mut self, v: i8) -> &mut Self {
        self.u8(v as u8)
    }
    pub fn bool(&mut self, v: bool) -> &mut Self {
        self.u8(v as u8)
    }
    pub fn u16(&mut self, v: u16) -> &mut Self {
        self.bytes(&v.to_be_bytes())
    }
    pub fn i16(&mut self, v: i16) -> &mut Self {
        self.bytes(&v.to_be_bytes())
    }
    pub fn i32(&mut self, v: i32) -> &mut Self {
        self.bytes(&v.to_be_bytes())
    }
    pub fn i64(&mut self, v: i64) -> &mut Self {
        self.bytes(&v.to_be_bytes())
    }
    pub fn f32(&mut self, v: f32) -> &mut Self {
        self.bytes(&v.to_be_bytes())
    }
    pub fn f64(&mut self, v: f64) -> &mut Self {
        self.bytes(&v.to_be_bytes())
    }
    pub fn uuid(&mut self, v: u128) -> &mut Self {
        self.bytes(&v.to_be_bytes())
    }
    pub fn position_packed(&mut self, p: BlockPos) -> &mut Self {
        self.i64(p.pack())
    }
    pub fn varint(&mut self, v: i32) -> &mut Self {
        write_varint(&mut self.buf, v);
        self
    }
    pub fn varlong(&mut self, v: i64) -> &mut Self {
        let mut v = v as u64;
        loop {
            if v & !0x7F == 0 {
                self.buf.push(v as u8);
                return self;
            }
            self.buf.push((v as u8 & 0x7F) | 0x80);
            v >>= 7;
        }
    }
    pub fn string(&mut self, s: &str) -> &mut Self {
        self.varint(s.len() as i32).bytes(s.as_bytes())
    }
    pub fn byte_array(&mut self, b: &[u8]) -> &mut Self {
        self.varint(b.len() as i32).bytes(b)
    }
    pub fn bitset(&mut self, longs: &[u64]) -> &mut Self {
        self.varint(longs.len() as i32);
        for l in longs {
            self.i64(*l as i64);
        }
        self
    }
    pub fn option<T>(&mut self, v: Option<&T>, f: impl FnOnce(&mut Self, &T)) -> &mut Self {
        self.bool(v.is_some());
        if let Some(v) = v {
            f(self, v);
        }
        self
    }
}

pub fn write_varint(buf: &mut Vec<u8>, v: i32) {
    let mut v = v as u32;
    loop {
        if v & !0x7F == 0 {
            buf.push(v as u8);
            return;
        }
        buf.push((v as u8 & 0x7F) | 0x80);
        v >>= 7;
    }
}

pub fn varint_len(v: i32) -> usize {
    let v = v as u32;
    match v {
        0..=0x7F => 1,
        0x80..=0x3FFF => 2,
        0x4000..=0x1F_FFFF => 3,
        0x20_0000..=0xFFF_FFFF => 4,
        _ => 5,
    }
}

/// Format a UUID in the dashed form.
pub fn uuid_to_string(u: u128) -> String {
    let h = format!("{u:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

pub fn parse_uuid(s: &str) -> Option<u128> {
    let hex: String = s.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 {
        return None;
    }
    u128::from_str_radix(&hex, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varint_vectors() {
        // Vectors from the protocol documentation.
        let cases: &[(i32, &[u8])] = &[
            (0, &[0x00]),
            (1, &[0x01]),
            (127, &[0x7f]),
            (128, &[0x80, 0x01]),
            (255, &[0xff, 0x01]),
            (25565, &[0xdd, 0xc7, 0x01]),
            (2097151, &[0xff, 0xff, 0x7f]),
            (2147483647, &[0xff, 0xff, 0xff, 0xff, 0x07]),
            (-1, &[0xff, 0xff, 0xff, 0xff, 0x0f]),
            (-2147483648, &[0x80, 0x80, 0x80, 0x80, 0x08]),
        ];
        for (v, bytes) in cases {
            let mut w = Writer::new();
            w.varint(*v);
            assert_eq!(&w.buf, bytes, "encode {v}");
            assert_eq!(varint_len(*v), bytes.len());
            assert_eq!(Reader::new(bytes).varint().unwrap(), *v, "decode {v}");
        }
        assert_eq!(
            Reader::new(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x01]).varint(),
            Err(ProtoError::VarIntTooLong)
        );
        assert_eq!(Reader::new(&[0x80]).varint(), Err(ProtoError::Eof));
    }

    #[test]
    fn varlong_vectors() {
        let cases: &[(i64, &[u8])] = &[
            (0, &[0x00]),
            (2147483647, &[0xff, 0xff, 0xff, 0xff, 0x07]),
            (
                9223372036854775807,
                &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f],
            ),
            (
                -1,
                &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01],
            ),
        ];
        for (v, bytes) in cases {
            let mut w = Writer::new();
            w.varlong(*v);
            assert_eq!(&w.buf, bytes);
            assert_eq!(Reader::new(bytes).varlong().unwrap(), *v);
        }
    }

    #[test]
    fn position_round_trip() {
        for p in [
            BlockPos { x: 0, y: 0, z: 0 },
            BlockPos {
                x: -1,
                y: -64,
                z: -1,
            },
            BlockPos {
                x: 33554431,
                y: 2047,
                z: -33554432,
            },
            BlockPos {
                x: 18357644,
                y: 831,
                z: -20882616,
            },
        ] {
            assert_eq!(BlockPos::unpack(p.pack()), p);
        }
        // Example from the protocol docs.
        assert_eq!(
            BlockPos::unpack(0x4607_632C_15B4_833F),
            BlockPos {
                x: 18357644,
                y: 831,
                z: -20882616
            }
        );
    }

    #[test]
    fn string_limits() {
        let mut w = Writer::new();
        w.string("héllo");
        assert_eq!(Reader::new(&w.buf).string(5).unwrap(), "héllo");
        assert!(matches!(
            Reader::new(&w.buf).string(4),
            Err(ProtoError::StringTooLong { .. })
        ));
    }

    #[test]
    fn uuid_format() {
        let u = parse_uuid("069a79f4-44e9-4726-a5be-fca90e38aaf5").unwrap();
        assert_eq!(uuid_to_string(u), "069a79f4-44e9-4726-a5be-fca90e38aaf5");
    }
}
