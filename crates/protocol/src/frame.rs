//! Packet framing: length prefix, optional zlib compression, optional AES/CFB8 encryption.
//!
//! Wire layout (after decryption):
//!   uncompressed:  VarInt len | VarInt id | body
//!   compressed:    VarInt len | VarInt data_len (0 = not compressed) | zlib(id | body) or (id | body)

use crate::codec::{varint_len, write_varint, ProtoError, Reader};
use crate::crypto::cfb8::Cfb8;
use std::io::{self, Read, Write};

/// Vanilla limit for one frame on the wire (3-byte VarInt).
pub const MAX_FRAME: usize = (1 << 21) - 1;
/// Vanilla limit for the decompressed payload (CompressionDecoder.MAXIMUM_UNCOMPRESSED_LENGTH).
pub const MAX_UNCOMPRESSED: usize = 1 << 23;

fn invalid(e: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}

/// A decoded packet: id plus body bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawPacket {
    pub id: i32,
    pub body: Vec<u8>,
}

impl RawPacket {
    pub fn reader(&self) -> Reader<'_> {
        Reader::new(&self.body)
    }
}

#[derive(Default)]
pub struct FrameReader {
    /// Decrypted bytes not yet consumed.
    buf: Vec<u8>,
    start: usize,
    cipher: Option<Cfb8>,
    threshold: Option<usize>,
    /// Total wire bytes read, for stats.
    pub bytes_in: u64,
}

impl FrameReader {
    pub fn new() -> Self {
        Self::default()
    }

    /// Call right after the packet that switches encryption on has been consumed. Bytes already
    /// buffered past that packet arrived encrypted, so they are decrypted now.
    pub fn enable_encryption(&mut self, secret: &[u8; 16]) {
        let mut c = Cfb8::new(secret);
        c.decrypt(&mut self.buf[self.start..]);
        self.cipher = Some(c);
    }

    pub fn set_compression(&mut self, threshold: i32) {
        self.threshold = (threshold >= 0).then_some(threshold as usize);
    }

    /// Feed raw wire bytes (e.g. from a non-blocking socket).
    pub fn feed(&mut self, data: &[u8]) {
        self.bytes_in += data.len() as u64;
        let at = self.buf.len();
        self.buf.extend_from_slice(data);
        if let Some(c) = &mut self.cipher {
            c.decrypt(&mut self.buf[at..]);
        }
    }

    /// Try to extract one complete packet from buffered bytes.
    pub fn try_next(&mut self) -> io::Result<Option<RawPacket>> {
        let avail = &self.buf[self.start..];
        // Parse the length VarInt without consuming.
        let mut len: usize = 0;
        let mut hdr = 0;
        loop {
            let Some(&b) = avail.get(hdr) else {
                return Ok(None);
            };
            len |= ((b & 0x7F) as usize) << (7 * hdr);
            hdr += 1;
            if b & 0x80 == 0 {
                break;
            }
            if hdr >= 3 {
                return Err(invalid("frame length VarInt too long"));
            }
        }
        if len == 0 || len > MAX_FRAME {
            return Err(invalid(format!("bad frame length {len}")));
        }
        if avail.len() < hdr + len {
            return Ok(None);
        }
        let frame = &avail[hdr..hdr + len];
        let payload = self.decode_payload(frame)?;
        self.start += hdr + len;
        // Compact occasionally so the buffer doesn't grow without bound.
        if self.start > 64 * 1024 && self.start * 2 > self.buf.len() {
            self.buf.drain(..self.start);
            self.start = 0;
        }
        let mut r = Reader::new(&payload);
        let id = r.varint().map_err(invalid)?;
        let off = r.position();
        let mut body = payload;
        body.drain(..off);
        Ok(Some(RawPacket { id, body }))
    }

    fn decode_payload(&self, frame: &[u8]) -> io::Result<Vec<u8>> {
        let Some(threshold) = self.threshold else {
            return Ok(frame.to_vec());
        };
        let mut r = Reader::new(frame);
        let data_len = r.varint().map_err(invalid)?;
        let rest = r.rest();
        if data_len == 0 {
            return Ok(rest.to_vec());
        }
        if data_len < 0 || data_len as usize > MAX_UNCOMPRESSED {
            return Err(invalid(format!("bad uncompressed length {data_len}")));
        }
        let _ = threshold; // Vanilla rejects data_len < threshold; we accept it to be lenient with custom servers.
        let out = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(rest, data_len as usize)
            .map_err(|e| invalid(ProtoError::Compression(format!("{:?}", e.status))))?;
        if out.len() != data_len as usize {
            return Err(invalid(format!(
                "decompressed {} bytes, header said {data_len}",
                out.len()
            )));
        }
        Ok(out)
    }

    /// Blocking read of the next packet.
    pub fn read_packet(&mut self, src: &mut impl Read) -> io::Result<RawPacket> {
        let mut chunk = [0u8; 16 * 1024];
        loop {
            if let Some(p) = self.try_next()? {
                return Ok(p);
            }
            let n = src.read(&mut chunk)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "connection closed",
                ));
            }
            self.feed(&chunk[..n]);
        }
    }
}

#[derive(Default)]
pub struct FrameWriter {
    cipher: Option<Cfb8>,
    threshold: Option<usize>,
    pub bytes_out: u64,
}

impl FrameWriter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn enable_encryption(&mut self, secret: &[u8; 16]) {
        self.cipher = Some(Cfb8::new(secret));
    }

    pub fn set_compression(&mut self, threshold: i32) {
        self.threshold = (threshold >= 0).then_some(threshold as usize);
    }

    /// Build the on-wire bytes for one packet (encrypted if enabled).
    pub fn encode(&mut self, id: i32, body: &[u8]) -> Vec<u8> {
        let inner_len = varint_len(id) + body.len();
        let mut out = Vec::with_capacity(inner_len + 10);
        match self.threshold {
            None => {
                write_varint(&mut out, inner_len as i32);
                write_varint(&mut out, id);
                out.extend_from_slice(body);
            }
            Some(t) if inner_len < t => {
                write_varint(&mut out, (inner_len + 1) as i32);
                out.push(0);
                write_varint(&mut out, id);
                out.extend_from_slice(body);
            }
            Some(_) => {
                let mut raw = Vec::with_capacity(inner_len);
                write_varint(&mut raw, id);
                raw.extend_from_slice(body);
                let z = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
                let mut inner = Vec::with_capacity(z.len() + 5);
                write_varint(&mut inner, inner_len as i32);
                inner.extend_from_slice(&z);
                write_varint(&mut out, inner.len() as i32);
                out.extend_from_slice(&inner);
            }
        }
        if let Some(c) = &mut self.cipher {
            c.encrypt(&mut out);
        }
        self.bytes_out += out.len() as u64;
        out
    }

    pub fn write_packet(&mut self, dst: &mut impl Write, id: i32, body: &[u8]) -> io::Result<()> {
        let bytes = self.encode(id, body);
        dst.write_all(&bytes)?;
        dst.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pipe(w: &mut FrameWriter, r: &mut FrameReader, id: i32, body: &[u8]) -> RawPacket {
        let bytes = w.encode(id, body);
        // Feed one byte at a time to exercise partial-frame handling.
        let mut got = None;
        for b in &bytes {
            assert!(got.is_none(), "packet completed early");
            r.feed(std::slice::from_ref(b));
            got = r.try_next().unwrap();
        }
        got.expect("packet incomplete")
    }

    #[test]
    fn plain_compressed_encrypted() {
        let mut w = FrameWriter::new();
        let mut r = FrameReader::new();
        let small = b"hello".to_vec();
        let big: Vec<u8> = (0..5000u32).map(|i| (i % 7) as u8).collect();

        assert_eq!(
            pipe(&mut w, &mut r, 0x10, &small),
            RawPacket {
                id: 0x10,
                body: small.clone()
            }
        );

        w.set_compression(256);
        r.set_compression(256);
        assert_eq!(pipe(&mut w, &mut r, 0x01, &small).body, small);
        let enc = w.encode(0x25, &big);
        assert!(enc.len() < big.len() / 4, "big packet should compress");
        r.feed(&enc);
        assert_eq!(
            r.try_next().unwrap().unwrap(),
            RawPacket {
                id: 0x25,
                body: big.clone()
            }
        );

        let secret = [0x42; 16];
        w.enable_encryption(&secret);
        r.enable_encryption(&secret);
        assert_eq!(pipe(&mut w, &mut r, 0x7F, &big).body, big);
        assert_eq!(pipe(&mut w, &mut r, 300, &[]).id, 300);
    }

    #[test]
    fn rejects_oversized_frames() {
        let mut r = FrameReader::new();
        r.feed(&[0xFF, 0xFF, 0xFF, 0x01]);
        assert!(r.try_next().is_err());

        // Compressed header claiming more than 8 MiB.
        let mut r = FrameReader::new();
        r.set_compression(0);
        let mut f = Vec::new();
        let mut inner = Vec::new();
        write_varint(&mut inner, (MAX_UNCOMPRESSED + 1) as i32);
        inner.extend_from_slice(&[0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01]);
        write_varint(&mut f, inner.len() as i32);
        f.extend(inner);
        r.feed(&f);
        assert!(r.try_next().is_err());
    }
}
