//! Paletted containers (1.20.4 wire format), kept in the same packed form in memory.
//!
//! Wire: u8 bits | palette | VarInt long count | longs. Entries never span two longs.
//!   bits 0          single value (VarInt), long count 0
//!   blocks 1..=8    indirect palette (vanilla stores 1..=3 as 4); biomes 1..=3
//!   above that      direct: values are global ids

use mc_protocol::codec::{ProtoError, Reader, Result, Writer};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 16x16x16 block states.
    Blocks,
    /// 4x4x4 biomes.
    Biomes,
}

impl Kind {
    pub const fn size(self) -> usize {
        match self {
            Kind::Blocks => 4096,
            Kind::Biomes => 64,
        }
    }

    const fn max_indirect_bits(self) -> u8 {
        match self {
            Kind::Blocks => 8,
            Kind::Biomes => 3,
        }
    }

    const fn min_indirect_bits(self) -> u8 {
        match self {
            Kind::Blocks => 4,
            Kind::Biomes => 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Palette {
    Single(u32),
    Indirect(Vec<u32>),
    Direct,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PalettedContainer {
    kind: Kind,
    palette: Palette,
    bits: u8,
    /// Bits used when the palette is direct (registry size dependent).
    direct_bits: u8,
    data: Vec<u64>,
}

fn longs_for(size: usize, bits: u8) -> usize {
    let per = 64 / bits as usize;
    size.div_ceil(per)
}

impl PalettedContainer {
    pub fn single(kind: Kind, value: u32, direct_bits: u8) -> Self {
        PalettedContainer {
            kind,
            palette: Palette::Single(value),
            bits: 0,
            direct_bits,
            data: Vec::new(),
        }
    }

    pub fn read(r: &mut Reader, kind: Kind, direct_bits: u8) -> Result<Self> {
        let bits = r.u8()?;
        let palette = if bits == 0 {
            Palette::Single(r.varint()? as u32)
        } else if bits <= kind.max_indirect_bits() {
            let n = r.len("palette", 1 << kind.max_indirect_bits())?;
            if n == 0 {
                return Err(ProtoError::Malformed("empty palette".into()));
            }
            Palette::Indirect(
                (0..n)
                    .map(|_| Ok(r.varint()? as u32))
                    .collect::<Result<_>>()?,
            )
        } else {
            if bits > 32 {
                return Err(ProtoError::Malformed(format!("{bits} bits per entry")));
            }
            Palette::Direct
        };
        let n = r.len("paletted data", 4096)?;
        let expected = if bits == 0 {
            0
        } else {
            longs_for(kind.size(), bits)
        };
        if n != expected {
            // Vanilla clients also tolerate a non-empty array for single-valued containers.
            if bits != 0 {
                return Err(ProtoError::Malformed(format!(
                    "{kind:?}: {n} longs for {bits} bits, expected {expected}"
                )));
            }
        }
        let mut data = Vec::with_capacity(expected);
        for _ in 0..n {
            data.push(r.i64()? as u64);
        }
        if bits == 0 {
            data.clear();
        }
        let c = PalettedContainer {
            kind,
            palette,
            bits,
            direct_bits,
            data,
        };
        if let Palette::Indirect(p) = &c.palette {
            // Reject indices outside the palette up front so lookups never fail later.
            let len = p.len() as u32;
            for i in 0..kind.size() {
                if c.index(i) >= len {
                    return Err(ProtoError::Malformed(format!(
                        "palette index out of range at {i}"
                    )));
                }
            }
        }
        Ok(c)
    }

    pub fn write(&self, w: &mut Writer) {
        w.u8(self.bits);
        match &self.palette {
            Palette::Single(v) => {
                w.varint(*v as i32);
            }
            Palette::Indirect(p) => {
                w.varint(p.len() as i32);
                for v in p {
                    w.varint(*v as i32);
                }
            }
            Palette::Direct => {}
        }
        w.varint(self.data.len() as i32);
        for l in &self.data {
            w.i64(*l as i64);
        }
    }

    #[inline]
    fn index(&self, i: usize) -> u32 {
        let bits = self.bits as usize;
        let per = 64 / bits;
        let mask = (1u64 << bits) - 1;
        ((self.data[i / per] >> ((i % per) * bits)) & mask) as u32
    }

    #[inline]
    fn set_index(&mut self, i: usize, v: u32) {
        let bits = self.bits as usize;
        let per = 64 / bits;
        let mask = (1u64 << bits) - 1;
        let shift = (i % per) * bits;
        let l = &mut self.data[i / per];
        *l = (*l & !(mask << shift)) | ((v as u64 & mask) << shift);
    }

    pub fn get(&self, i: usize) -> u32 {
        match &self.palette {
            Palette::Single(v) => *v,
            Palette::Indirect(p) => p[self.index(i) as usize],
            Palette::Direct => self.index(i),
        }
    }

    pub fn is_single(&self) -> Option<u32> {
        match self.palette {
            Palette::Single(v) => Some(v),
            _ => None,
        }
    }

    /// Decode every entry (meshing reads whole sections at once).
    pub fn unpack_into(&self, out: &mut [u16]) {
        assert_eq!(out.len(), self.kind.size());
        match &self.palette {
            Palette::Single(v) => out.fill(*v as u16),
            Palette::Indirect(p) => {
                for (i, o) in out.iter_mut().enumerate() {
                    *o = p[self.index(i) as usize] as u16;
                }
            }
            Palette::Direct => {
                for (i, o) in out.iter_mut().enumerate() {
                    *o = self.index(i) as u16;
                }
            }
        }
    }

    pub fn set(&mut self, i: usize, value: u32) {
        match &self.palette {
            Palette::Single(v) => {
                if *v == value {
                    return;
                }
                let old = *v;
                self.repack(
                    Palette::Indirect(vec![old, value]),
                    self.kind.min_indirect_bits(),
                    |_| 0,
                );
                self.set_index(i, 1);
            }
            Palette::Indirect(p) => {
                if let Some(idx) = p.iter().position(|x| *x == value) {
                    self.set_index(i, idx as u32);
                    return;
                }
                let mut palette = p.clone();
                palette.push(value);
                let idx = palette.len() - 1;
                if idx < 1 << self.bits {
                    self.palette = Palette::Indirect(palette);
                    self.set_index(i, idx as u32);
                } else if self.bits < self.kind.max_indirect_bits() {
                    self.repack(Palette::Indirect(palette), self.bits + 1, |ix| ix);
                    self.set_index(i, idx as u32);
                } else {
                    self.repack(Palette::Direct, self.direct_bits, |ix| palette[ix as usize]);
                    self.set_index(i, value);
                }
            }
            Palette::Direct => self.set_index(i, value),
        }
    }

    /// Re-encode all entries with a new palette and width; `map` converts old index -> new index.
    fn repack(&mut self, palette: Palette, bits: u8, map: impl Fn(u32) -> u32) {
        let size = self.kind.size();
        let old: Vec<u32> = if self.bits == 0 {
            vec![0; size]
        } else {
            (0..size).map(|i| self.index(i)).collect()
        };
        self.bits = bits;
        self.palette = palette;
        self.data = vec![0; longs_for(size, bits)];
        for (i, ix) in old.into_iter().enumerate() {
            self.set_index(i, map(ix));
        }
    }

    /// Heap bytes used, for memory accounting.
    pub fn heap_bytes(&self) -> usize {
        self.data.capacity() * 8
            + match &self.palette {
                Palette::Indirect(p) => p.capacity() * 4,
                _ => 0,
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(c: &PalettedContainer) -> PalettedContainer {
        let mut w = Writer::new();
        c.write(&mut w);
        let mut r = Reader::new(&w.buf);
        let back = PalettedContainer::read(&mut r, c.kind, c.direct_bits).unwrap();
        assert_eq!(r.remaining(), 0);
        back
    }

    #[test]
    fn grows_through_all_widths_and_round_trips() {
        let mut c = PalettedContainer::single(Kind::Blocks, 0, 15);
        let mut model = vec![0u32; 4096];
        // 300 distinct values forces single -> 4..8 bit indirect -> direct.
        for i in 0..4096 {
            let v = ((i * 7919) % 300) as u32 * 50;
            c.set(i, v);
            model[i] = v;
            if i % 997 == 0 {
                let back = round_trip(&c);
                assert!((0..4096).all(|j| back.get(j) == model[j]));
            }
        }
        assert_eq!(c.palette, Palette::Direct);
        assert_eq!(c.bits, 15);
        assert!((0..4096).all(|j| c.get(j) == model[j]));
        let mut out = vec![0u16; 4096];
        round_trip(&c).unpack_into(&mut out);
        assert!(out.iter().zip(&model).all(|(a, b)| *a as u32 == *b));
    }

    #[test]
    fn biomes() {
        let mut c = PalettedContainer::single(Kind::Biomes, 3, 6);
        for i in 0..64 {
            c.set(i, (i % 5) as u32);
        }
        assert_eq!(c.bits, 3);
        for i in 0..64 {
            assert_eq!(round_trip(&c).get(i), (i % 5) as u32);
        }
        for i in 0..64 {
            c.set(i, i as u32);
        }
        assert_eq!(c.palette, Palette::Direct);
        assert_eq!(c.bits, 6);
        assert_eq!(round_trip(&c).get(63), 63);
    }

    #[test]
    fn rejects_bad_data() {
        // 4 bits but only 1 long.
        let mut w = Writer::new();
        w.u8(4).varint(1).varint(5).varint(1).i64(0);
        assert!(PalettedContainer::read(&mut Reader::new(&w.buf), Kind::Blocks, 15).is_err());
        // Index 1 with a one-entry palette.
        let mut w = Writer::new();
        w.u8(4).varint(1).varint(5).varint(256).i64(1);
        for _ in 1..256 {
            w.i64(0);
        }
        assert!(PalettedContainer::read(&mut Reader::new(&w.buf), Kind::Blocks, 15).is_err());
    }
}
