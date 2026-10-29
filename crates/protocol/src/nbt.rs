//! NBT. Since 1.20.2 the network form has a nameless root: one type byte, then the payload.
//! Strings use Java's "modified UTF-8" (CESU-8 with NUL as C0 80).

use crate::codec::{ProtoError, Reader, Result};

const MAX_DEPTH: usize = 512;

#[derive(Debug, Clone, PartialEq)]
pub enum Nbt {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Vec<i8>),
    String(String),
    /// Element type id is kept so empty lists round-trip exactly.
    List(u8, Vec<Nbt>),
    /// Insertion order is preserved; lookups are linear, which is fine for protocol-sized compounds.
    Compound(Vec<(String, Nbt)>),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

impl Nbt {
    pub fn type_id(&self) -> u8 {
        match self {
            Nbt::Byte(_) => 1,
            Nbt::Short(_) => 2,
            Nbt::Int(_) => 3,
            Nbt::Long(_) => 4,
            Nbt::Float(_) => 5,
            Nbt::Double(_) => 6,
            Nbt::ByteArray(_) => 7,
            Nbt::String(_) => 8,
            Nbt::List(..) => 9,
            Nbt::Compound(_) => 10,
            Nbt::IntArray(_) => 11,
            Nbt::LongArray(_) => 12,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Nbt> {
        match self {
            Nbt::Compound(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Nbt::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Nbt::Byte(v) => Some(v as i64),
            Nbt::Short(v) => Some(v as i64),
            Nbt::Int(v) => Some(v as i64),
            Nbt::Long(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[Nbt]> {
        match self {
            Nbt::List(_, v) => Some(v),
            _ => None,
        }
    }

    pub fn as_compound(&self) -> Option<&[(String, Nbt)]> {
        match self {
            Nbt::Compound(v) => Some(v),
            _ => None,
        }
    }
}

/// Read a network (nameless-root) NBT value. Type 0 (TAG_End) as root means "no value".
pub fn read_network(r: &mut Reader) -> Result<Option<Nbt>> {
    let ty = r.u8()?;
    if ty == 0 {
        return Ok(None);
    }
    read_payload(r, ty, 0).map(Some)
}

/// Read a disk-style NBT value with a named root (used by level/structure files, not the 1.20.4 wire).
pub fn read_named(r: &mut Reader) -> Result<(String, Nbt)> {
    let ty = r.u8()?;
    if ty == 0 {
        return Err(ProtoError::BadNbt("root is TAG_End".into()));
    }
    let name = read_string(r)?;
    Ok((name, read_payload(r, ty, 0)?))
}

/// Write a disk-style NBT value with a named root (e.g. `servers.dat`).
pub fn write_named(out: &mut Vec<u8>, name: &str, v: &Nbt) {
    out.push(v.type_id());
    write_string(out, name);
    write_payload(out, v);
}

pub fn write_network(out: &mut Vec<u8>, v: Option<&Nbt>) {
    match v {
        None => out.push(0),
        Some(v) => {
            out.push(v.type_id());
            write_payload(out, v);
        }
    }
}

fn len(r: &mut Reader, what: &'static str) -> Result<usize> {
    let n = r.i32()?;
    if n < 0 {
        return Err(ProtoError::BadNbt(format!("negative {what} length")));
    }
    // Every element is at least one byte; reject lengths that can't fit in what's left.
    if n as usize > r.remaining() {
        return Err(ProtoError::BadNbt(format!(
            "{what} length {n} exceeds remaining {}",
            r.remaining()
        )));
    }
    Ok(n as usize)
}

fn read_payload(r: &mut Reader, ty: u8, depth: usize) -> Result<Nbt> {
    if depth > MAX_DEPTH {
        return Err(ProtoError::BadNbt("nesting too deep".into()));
    }
    Ok(match ty {
        1 => Nbt::Byte(r.i8()?),
        2 => Nbt::Short(r.i16()?),
        3 => Nbt::Int(r.i32()?),
        4 => Nbt::Long(r.i64()?),
        5 => Nbt::Float(r.f32()?),
        6 => Nbt::Double(r.f64()?),
        7 => {
            let n = len(r, "byte array")?;
            Nbt::ByteArray(r.bytes(n)?.iter().map(|b| *b as i8).collect())
        }
        8 => Nbt::String(read_string(r)?),
        9 => {
            let elem = r.u8()?;
            let n = r.i32()?;
            if n <= 0 {
                Nbt::List(elem, Vec::new())
            } else {
                if elem == 0 {
                    return Err(ProtoError::BadNbt("non-empty list of TAG_End".into()));
                }
                if n as usize > r.remaining() {
                    return Err(ProtoError::BadNbt("list length exceeds packet".into()));
                }
                let mut items = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    items.push(read_payload(r, elem, depth + 1)?);
                }
                Nbt::List(elem, items)
            }
        }
        10 => {
            let mut entries = Vec::new();
            loop {
                let t = r.u8()?;
                if t == 0 {
                    break;
                }
                let name = read_string(r)?;
                entries.push((name, read_payload(r, t, depth + 1)?));
            }
            Nbt::Compound(entries)
        }
        11 => {
            let n = len(r, "int array")?;
            Nbt::IntArray((0..n).map(|_| r.i32()).collect::<Result<_>>()?)
        }
        12 => {
            let n = len(r, "long array")?;
            Nbt::LongArray((0..n).map(|_| r.i64()).collect::<Result<_>>()?)
        }
        t => return Err(ProtoError::BadNbt(format!("unknown tag type {t}"))),
    })
}

fn write_payload(out: &mut Vec<u8>, v: &Nbt) {
    match v {
        Nbt::Byte(x) => out.push(*x as u8),
        Nbt::Short(x) => out.extend_from_slice(&x.to_be_bytes()),
        Nbt::Int(x) => out.extend_from_slice(&x.to_be_bytes()),
        Nbt::Long(x) => out.extend_from_slice(&x.to_be_bytes()),
        Nbt::Float(x) => out.extend_from_slice(&x.to_be_bytes()),
        Nbt::Double(x) => out.extend_from_slice(&x.to_be_bytes()),
        Nbt::ByteArray(a) => {
            out.extend_from_slice(&(a.len() as i32).to_be_bytes());
            out.extend(a.iter().map(|b| *b as u8));
        }
        Nbt::String(s) => write_string(out, s),
        Nbt::List(elem, items) => {
            let elem = items.first().map_or(*elem, Nbt::type_id);
            out.push(elem);
            out.extend_from_slice(&(items.len() as i32).to_be_bytes());
            for i in items {
                write_payload(out, i);
            }
        }
        Nbt::Compound(entries) => {
            for (k, v) in entries {
                out.push(v.type_id());
                write_string(out, k);
                write_payload(out, v);
            }
            out.push(0);
        }
        Nbt::IntArray(a) => {
            out.extend_from_slice(&(a.len() as i32).to_be_bytes());
            for x in a {
                out.extend_from_slice(&x.to_be_bytes());
            }
        }
        Nbt::LongArray(a) => {
            out.extend_from_slice(&(a.len() as i32).to_be_bytes());
            for x in a {
                out.extend_from_slice(&x.to_be_bytes());
            }
        }
    }
}

fn read_string(r: &mut Reader) -> Result<String> {
    let n = r.u16()? as usize;
    decode_mutf8(r.bytes(n)?)
}

fn write_string(out: &mut Vec<u8>, s: &str) {
    let enc = encode_mutf8(s);
    out.extend_from_slice(&(enc.len() as u16).to_be_bytes());
    out.extend_from_slice(&enc);
}

pub fn decode_mutf8(b: &[u8]) -> Result<String> {
    // Fast path: plain ASCII without NUL is identical in both encodings.
    if b.iter().all(|&c| c != 0 && c < 0x80) {
        return Ok(String::from_utf8(b.to_vec()).unwrap());
    }
    let bad = || ProtoError::BadNbt("invalid modified UTF-8".into());
    let mut units: Vec<u16> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c < 0x80 {
            units.push(c as u16);
            i += 1;
        } else if c & 0xE0 == 0xC0 {
            let c2 = *b.get(i + 1).ok_or_else(bad)?;
            units.push((((c & 0x1F) as u16) << 6) | (c2 & 0x3F) as u16);
            i += 2;
        } else if c & 0xF0 == 0xE0 {
            let c2 = *b.get(i + 1).ok_or_else(bad)?;
            let c3 = *b.get(i + 2).ok_or_else(bad)?;
            units.push(
                (((c & 0x0F) as u16) << 12) | (((c2 & 0x3F) as u16) << 6) | (c3 & 0x3F) as u16,
            );
            i += 3;
        } else {
            return Err(bad());
        }
    }
    // Lone surrogates can appear in Java strings; replace rather than fail.
    Ok(String::from_utf16_lossy(&units))
}

pub fn encode_mutf8(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for u in s.encode_utf16() {
        match u {
            0x0001..=0x007F => out.push(u as u8),
            0x0000 | 0x0080..=0x07FF => {
                out.push(0xC0 | (u >> 6) as u8);
                out.push(0x80 | (u & 0x3F) as u8);
            }
            _ => {
                out.push(0xE0 | (u >> 12) as u8);
                out.push(0x80 | ((u >> 6) & 0x3F) as u8);
                out.push(0x80 | (u & 0x3F) as u8);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Nbt {
        Nbt::Compound(vec![
            ("byte".into(), Nbt::Byte(-5)),
            ("short".into(), Nbt::Short(12345)),
            ("int".into(), Nbt::Int(-7)),
            ("long".into(), Nbt::Long(i64::MIN)),
            ("float".into(), Nbt::Float(0.5)),
            ("double".into(), Nbt::Double(-1.25)),
            ("bytes".into(), Nbt::ByteArray(vec![1, -2, 3])),
            ("str".into(), Nbt::String("nul\0 é 😀".into())),
            ("empty".into(), Nbt::List(0, vec![])),
            ("list".into(), Nbt::List(3, vec![Nbt::Int(1), Nbt::Int(2)])),
            (
                "nested".into(),
                Nbt::Compound(vec![("x".into(), Nbt::String("y".into()))]),
            ),
            ("ints".into(), Nbt::IntArray(vec![1, 2, 3])),
            ("longs".into(), Nbt::LongArray(vec![-1, 0, 1])),
        ])
    }

    #[test]
    fn network_round_trip() {
        let v = sample();
        let mut buf = Vec::new();
        write_network(&mut buf, Some(&v));
        let mut r = Reader::new(&buf);
        assert_eq!(read_network(&mut r).unwrap(), Some(v));
        assert_eq!(r.remaining(), 0);
    }

    #[test]
    fn mutf8_matches_java() {
        // Java: "\0".getBytes in DataOutput.writeUTF -> C0 80; U+1F600 -> surrogate pair, 6 bytes.
        assert_eq!(encode_mutf8("\0"), vec![0xC0, 0x80]);
        assert_eq!(encode_mutf8("😀"), vec![0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80]);
        assert_eq!(
            decode_mutf8(&[0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80]).unwrap(),
            "😀"
        );
    }

    #[test]
    fn rejects_hostile_lengths() {
        // Int array claiming 2^31-1 elements in a 9-byte buffer must fail fast, not allocate.
        let buf = [11u8, 0x7F, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0];
        assert!(read_network(&mut Reader::new(&buf)).is_err());
        assert_eq!(read_network(&mut Reader::new(&[0])).unwrap(), None);
    }

    #[test]
    fn string_root_text_component() {
        // 1.20.3+ text components may be a bare string tag.
        let buf = [8u8, 0, 2, b'h', b'i'];
        assert_eq!(
            read_network(&mut Reader::new(&buf)).unwrap(),
            Some(Nbt::String("hi".into()))
        );
    }
}
