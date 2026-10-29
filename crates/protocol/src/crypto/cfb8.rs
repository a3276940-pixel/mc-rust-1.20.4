//! AES-128/CFB8 stream cipher. The protocol uses the shared secret as both key and IV,
//! with one independent cipher state per direction.

use aes::cipher::{generic_array::GenericArray, BlockEncrypt, KeyInit};
use aes::Aes128;

pub struct Cfb8 {
    cipher: Aes128,
    shift: [u8; 16],
}

impl Cfb8 {
    pub fn new(secret: &[u8; 16]) -> Self {
        Cfb8 {
            cipher: Aes128::new(GenericArray::from_slice(secret)),
            shift: *secret,
        }
    }

    #[inline]
    fn keystream_byte(&self) -> u8 {
        let mut block = GenericArray::clone_from_slice(&self.shift);
        self.cipher.encrypt_block(&mut block);
        block[0]
    }

    #[inline]
    fn push(&mut self, cipher_byte: u8) {
        self.shift.copy_within(1.., 0);
        self.shift[15] = cipher_byte;
    }

    pub fn encrypt(&mut self, data: &mut [u8]) {
        for b in data {
            *b ^= self.keystream_byte();
            self.push(*b);
        }
    }

    pub fn decrypt(&mut self, data: &mut [u8]) {
        for b in data {
            let c = *b;
            *b ^= self.keystream_byte();
            self.push(c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /// NIST SP 800-38A F.3.7 CFB8-AES128.Encrypt (different key and IV there, so we set them directly).
    #[test]
    fn nist_cfb8_vector() {
        let key: [u8; 16] = unhex("2b7e151628aed2a6abf7158809cf4f3c")
            .try_into()
            .unwrap();
        let iv: [u8; 16] = unhex("000102030405060708090a0b0c0d0e0f")
            .try_into()
            .unwrap();
        let mut enc = Cfb8 {
            cipher: Aes128::new(GenericArray::from_slice(&key)),
            shift: iv,
        };
        let mut data = unhex("6bc1bee22e409f96e93d7e117393172aae2d");
        enc.encrypt(&mut data);
        assert_eq!(data, unhex("3b79424c9c0dd436bace9e0ed4586a4f32b9"));

        let mut dec = Cfb8 {
            cipher: Aes128::new(GenericArray::from_slice(&key)),
            shift: iv,
        };
        dec.decrypt(&mut data);
        assert_eq!(data, unhex("6bc1bee22e409f96e93d7e117393172aae2d"));
    }

    #[test]
    fn stream_split_invariant() {
        let secret = [7u8; 16];
        let mut whole = (0..=255u8).collect::<Vec<_>>();
        let mut parts = whole.clone();
        Cfb8::new(&secret).encrypt(&mut whole);
        let mut c = Cfb8::new(&secret);
        let (a, b) = parts.split_at_mut(100);
        c.encrypt(a);
        c.encrypt(b);
        assert_eq!(whole, parts);
    }
}
