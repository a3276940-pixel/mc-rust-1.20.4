//! RSA public-key encryption with PKCS#1 v1.5 padding, which is all a client needs
//! (the server holds the private key). Operations on public data only, so the simple
//! non-constant-time bignum below leaks nothing secret beyond the plaintext length.

use crate::codec::{ProtoError, Result};

/// Little-endian base-2^32 unsigned integer, normalized (no high zero limbs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BigUint(Vec<u32>);

impl BigUint {
    pub fn from_be_bytes(b: &[u8]) -> Self {
        let mut limbs = Vec::with_capacity(b.len() / 4 + 1);
        for chunk in b.rchunks(4) {
            let mut w = [0u8; 4];
            w[4 - chunk.len()..].copy_from_slice(chunk);
            limbs.push(u32::from_be_bytes(w));
        }
        let mut n = BigUint(limbs);
        n.normalize();
        n
    }

    /// Big-endian bytes left-padded to exactly `len` (panics if it doesn't fit).
    pub fn to_be_bytes(&self, len: usize) -> Vec<u8> {
        let mut out = vec![0u8; len];
        for (i, limb) in self.0.iter().enumerate() {
            for (j, byte) in limb.to_le_bytes().iter().enumerate() {
                let idx = i * 4 + j;
                if idx < len {
                    out[len - 1 - idx] = *byte;
                } else {
                    assert_eq!(*byte, 0, "BigUint does not fit in {len} bytes");
                }
            }
        }
        out
    }

    fn normalize(&mut self) {
        while self.0.last() == Some(&0) {
            self.0.pop();
        }
    }

    pub fn bits(&self) -> usize {
        match self.0.last() {
            None => 0,
            Some(top) => (self.0.len() - 1) * 32 + (32 - top.leading_zeros() as usize),
        }
    }

    fn bit(&self, i: usize) -> bool {
        self.0.get(i / 32).is_some_and(|l| (l >> (i % 32)) & 1 == 1)
    }

    fn mul(&self, other: &Self) -> Self {
        let mut out = vec![0u32; self.0.len() + other.0.len()];
        for (i, &a) in self.0.iter().enumerate() {
            let mut carry = 0u64;
            for (j, &b) in other.0.iter().enumerate() {
                let t = out[i + j] as u64 + a as u64 * b as u64 + carry;
                out[i + j] = t as u32;
                carry = t >> 32;
            }
            out[i + other.0.len()] = carry as u32;
        }
        let mut n = BigUint(out);
        n.normalize();
        n
    }

    /// self mod m via binary long division. O(bits * limbs), plenty for a few 1024-bit ops.
    fn rem(&self, m: &Self) -> Self {
        assert!(!m.0.is_empty(), "modulus is zero");
        let mut r = vec![0u32; m.0.len() + 1];
        for i in (0..self.bits()).rev() {
            // r = (r << 1) | bit
            let mut carry = self.bit(i) as u32;
            for limb in r.iter_mut() {
                let next = *limb >> 31;
                *limb = (*limb << 1) | carry;
                carry = next;
            }
            if !lt(&r, &m.0) {
                sub_in_place(&mut r, &m.0);
            }
        }
        let mut n = BigUint(r);
        n.normalize();
        n
    }

    pub fn modpow(&self, exp: &Self, m: &Self) -> Self {
        let mut result = BigUint(vec![1]).rem(m);
        let base = self.rem(m);
        for i in (0..exp.bits()).rev() {
            result = result.mul(&result).rem(m);
            if exp.bit(i) {
                result = result.mul(&base).rem(m);
            }
        }
        result
    }
}

/// a < b for little-endian limb slices of possibly different lengths.
fn lt(a: &[u32], b: &[u32]) -> bool {
    let n = a.len().max(b.len());
    for i in (0..n).rev() {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x < y;
        }
    }
    false
}

fn sub_in_place(a: &mut [u32], b: &[u32]) {
    let mut borrow = 0i64;
    for (i, limb) in a.iter_mut().enumerate() {
        let t = *limb as i64 - b.get(i).copied().unwrap_or(0) as i64 - borrow;
        if t < 0 {
            *limb = (t + (1i64 << 32)) as u32;
            borrow = 1;
        } else {
            *limb = t as u32;
            borrow = 0;
        }
    }
}

pub struct RsaPublicKey {
    pub n: BigUint,
    pub e: BigUint,
}

impl RsaPublicKey {
    /// Parse an X.509 SubjectPublicKeyInfo (what the server sends in Encryption Request).
    pub fn from_spki_der(der: &[u8]) -> Result<Self> {
        let bad = |m: &'static str| ProtoError::Crypto(m);
        let mut top = Der::new(der);
        let mut spki = Der::new(top.expect(0x30).map_err(|_| bad("SPKI not a SEQUENCE"))?);
        let mut alg = Der::new(
            spki.expect(0x30)
                .map_err(|_| bad("missing AlgorithmIdentifier"))?,
        );
        const RSA_OID: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01];
        if alg.expect(0x06).map_err(|_| bad("missing OID"))? != RSA_OID {
            return Err(bad("key is not rsaEncryption"));
        }
        let bits = spki.expect(0x03).map_err(|_| bad("missing BIT STRING"))?;
        if bits.first() != Some(&0) {
            return Err(bad("BIT STRING has unused bits"));
        }
        let mut seq = Der::new(&bits[1..]);
        let mut key = Der::new(
            seq.expect(0x30)
                .map_err(|_| bad("RSAPublicKey not a SEQUENCE"))?,
        );
        let n = BigUint::from_be_bytes(key.expect(0x02).map_err(|_| bad("missing modulus"))?);
        let e = BigUint::from_be_bytes(key.expect(0x02).map_err(|_| bad("missing exponent"))?);
        if n.bits() < 512 || n.bits() > 4096 {
            return Err(bad("unsupported modulus size"));
        }
        Ok(RsaPublicKey { n, e })
    }

    pub fn size_bytes(&self) -> usize {
        self.n.bits().div_ceil(8)
    }

    /// RSAES-PKCS1-v1_5 encryption.
    pub fn encrypt_pkcs1v15(&self, msg: &[u8]) -> Result<Vec<u8>> {
        let k = self.size_bytes();
        if msg.len() + 11 > k {
            return Err(ProtoError::Crypto("message too long for RSA key"));
        }
        let mut em = vec![0u8; k];
        em[1] = 2;
        let ps = &mut em[2..k - msg.len() - 1];
        super::random_bytes(ps)?;
        for b in ps.iter_mut() {
            while *b == 0 {
                let mut one = [0u8; 1];
                super::random_bytes(&mut one)?;
                *b = one[0];
            }
        }
        em[k - msg.len()..].copy_from_slice(msg);
        let c = BigUint::from_be_bytes(&em).modpow(&self.e, &self.n);
        Ok(c.to_be_bytes(k))
    }
}

/// Undo PKCS#1 v1.5 type-2 padding. Used by the in-process test server only.
pub fn unpad_pkcs1v15(em: &[u8]) -> Option<&[u8]> {
    if em.len() < 11 || em[0] != 0 || em[1] != 2 {
        return None;
    }
    let sep = em[2..].iter().position(|&b| b == 0)? + 2;
    if sep < 10 {
        return None;
    }
    Some(&em[sep + 1..])
}

/// Build a SubjectPublicKeyInfo for (n, e). Used by the test server.
pub fn spki_der(n: &[u8], e: &[u8]) -> Vec<u8> {
    fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        let len = body.len();
        if len < 0x80 {
            out.push(len as u8);
        } else {
            let lb: Vec<u8> = len
                .to_be_bytes()
                .iter()
                .copied()
                .skip_while(|&b| b == 0)
                .collect();
            out.push(0x80 | lb.len() as u8);
            out.extend(lb);
        }
        out.extend_from_slice(body);
        out
    }
    fn int(b: &[u8]) -> Vec<u8> {
        let b: Vec<u8> = b.iter().copied().skip_while(|&x| x == 0).collect();
        let mut body = Vec::new();
        if b.first().is_some_and(|&x| x & 0x80 != 0) {
            body.push(0);
        }
        body.extend(b);
        tlv(0x02, &body)
    }
    let key = tlv(0x30, &[int(n), int(e)].concat());
    let mut bits = vec![0u8];
    bits.extend(key);
    let alg = tlv(
        0x30,
        &[
            tlv(
                0x06,
                &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01],
            ),
            vec![0x05, 0x00],
        ]
        .concat(),
    );
    tlv(0x30, &[alg, tlv(0x03, &bits)].concat())
}

struct Der<'a> {
    b: &'a [u8],
}

impl<'a> Der<'a> {
    fn new(b: &'a [u8]) -> Self {
        Der { b }
    }

    fn expect(&mut self, tag: u8) -> std::result::Result<&'a [u8], ()> {
        let (&t, rest) = self.b.split_first().ok_or(())?;
        if t != tag {
            return Err(());
        }
        let (&l0, mut rest) = rest.split_first().ok_or(())?;
        let len = if l0 < 0x80 {
            l0 as usize
        } else {
            let nb = (l0 & 0x7F) as usize;
            if nb == 0 || nb > 4 || rest.len() < nb {
                return Err(());
            }
            let len = rest[..nb]
                .iter()
                .fold(0usize, |a, &b| (a << 8) | b as usize);
            rest = &rest[nb..];
            len
        };
        if rest.len() < len {
            return Err(());
        }
        let (body, after) = rest.split_at(len);
        self.b = after;
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modpow_small() {
        let b = BigUint::from_be_bytes(&[4]);
        let e = BigUint::from_be_bytes(&[13]);
        let m = BigUint::from_be_bytes(&[0x01, 0xF1]); // 497
        assert_eq!(b.modpow(&e, &m), BigUint::from_be_bytes(&[0x01, 0xBD])); // 445
    }

    #[test]
    fn bytes_round_trip() {
        let v: Vec<u8> = (1..=37).collect();
        assert_eq!(BigUint::from_be_bytes(&v).to_be_bytes(37), v);
        assert_eq!(
            BigUint::from_be_bytes(&[0, 0, 5]).to_be_bytes(2),
            vec![0, 5]
        );
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /// Vector produced by `openssl pkeyutl -encrypt -pkeyopt rsa_padding_mode:none` with a fresh
    /// 1024-bit key: checks DER parsing and modpow against an independent implementation.
    #[test]
    fn openssl_raw_vector() {
        let der = unhex(concat!(
            "30819f300d06092a864886f70d010101050003818d0030818902818100cf2fe5fa8b85d1233db72ffdca72a2e1",
            "19a0c0baff2a4dc775c4e0c94d6cdcb09ae437145a700a62d35b631d6445f50de2ee01d67c669112e3ce2306",
            "3147b4f7e0ddef144954815ec4847ff310c370915d52c8c76b04fb4de9f5a9f700727eb6aa3b6e228c80c0b3",
            "7cf30b311cdb19d209480e2cbcf643254b9b81bfb2c407c90203010001"
        ));
        let expected = unhex(concat!(
            "0a5eba9b656dd2be181590a190503cc82f61ab1336eff2362ee29fb1d96cc0a823c3c2aaa5b61c490161ad61",
            "41857d7b26d40cd324566064f1e8ea8082219ddf7ab93005028f7b4cfc0e9c905a22d09f0056e14b4e8fd7b3",
            "66c22c900f00cbfc741c1cab70e9e051ddba67e3eb5912a684acef3841ed186564a75f7f5504b15e"
        ));
        let key = RsaPublicKey::from_spki_der(&der).unwrap();
        assert_eq!(key.size_bytes(), 128);
        let mut m = vec![0u8, 2];
        m.extend([b'x'; 109]);
        m.push(0);
        m.extend(b"sixteen-byte-key");
        let c = BigUint::from_be_bytes(&m)
            .modpow(&key.e, &key.n)
            .to_be_bytes(128);
        assert_eq!(c, expected);
    }

    #[test]
    fn pkcs1_padding_shape() {
        let n: Vec<u8> = std::iter::once(0xC3)
            .chain((0..127).map(|i| i as u8 | 1))
            .collect();
        let key = RsaPublicKey::from_spki_der(&spki_der(&n, &[1, 0, 1])).unwrap();
        let a = key.encrypt_pkcs1v15(b"0123456789abcdef").unwrap();
        let b = key.encrypt_pkcs1v15(b"0123456789abcdef").unwrap();
        assert_eq!(a.len(), 128);
        assert_ne!(a, b, "padding must be randomized");
        assert!(key.encrypt_pkcs1v15(&[0; 118]).is_err());
    }

    #[test]
    fn spki_round_trip() {
        let n: Vec<u8> = std::iter::once(0xC3)
            .chain((0..127).map(|i| i as u8 | 1))
            .collect();
        let der = spki_der(&n, &[1, 0, 1]);
        let k = RsaPublicKey::from_spki_der(&der).unwrap();
        assert_eq!(k.n.to_be_bytes(128), n);
        assert_eq!(k.e, BigUint::from_be_bytes(&[1, 0, 1]));
        assert_eq!(k.size_bytes(), 128);
    }
}
