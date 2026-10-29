pub mod cfb8;
pub mod digest;
pub mod rsa;

use crate::codec::{ProtoError, Result};

pub fn random_bytes(buf: &mut [u8]) -> Result<()> {
    getrandom::getrandom(buf).map_err(|_| ProtoError::Crypto("OS random source failed"))
}

pub fn shared_secret() -> Result<[u8; 16]> {
    let mut s = [0u8; 16];
    random_bytes(&mut s)?;
    Ok(s)
}

/// Minecraft's server hash: SHA-1 over (server id, shared secret, public key DER), printed as a
/// signed two's-complement big integer in lowercase hex (Java's `new BigInteger(digest).toString(16)`).
pub fn server_hash(server_id: &str, secret: &[u8], public_key_der: &[u8]) -> String {
    let mut h = digest::Sha1::new();
    h.update(server_id.as_bytes());
    h.update(secret);
    h.update(public_key_der);
    java_hex_digest(h.finish())
}

fn java_hex_digest(mut d: [u8; 20]) -> String {
    let negative = d[0] & 0x80 != 0;
    if negative {
        // Two's-complement negate.
        let mut carry = true;
        for b in d.iter_mut().rev() {
            *b = !*b;
            if carry {
                let (v, c) = b.overflowing_add(1);
                *b = v;
                carry = c;
            }
        }
    }
    let hex = digest::hex(&d);
    let trimmed = hex.trim_start_matches('0');
    let trimmed = if trimmed.is_empty() { "0" } else { trimmed };
    if negative {
        format!("-{trimmed}")
    } else {
        trimmed.to_owned()
    }
}

/// UUID the vanilla server assigns in offline mode: name-based (v3) MD5 of "OfflinePlayer:<name>".
pub fn offline_uuid(name: &str) -> u128 {
    let mut d = digest::md5(format!("OfflinePlayer:{name}").as_bytes());
    d[6] = (d[6] & 0x0f) | 0x30;
    d[8] = (d[8] & 0x3f) | 0x80;
    u128::from_be_bytes(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha1_java(s: &str) -> String {
        let mut h = digest::Sha1::new();
        h.update(s.as_bytes());
        java_hex_digest(h.finish())
    }

    #[test]
    fn minecraft_digest_vectors() {
        // Well-known vectors for the session-server hash format.
        assert_eq!(
            sha1_java("Notch"),
            "4ed1f46bbe04bc756bcb17c0c7ce3e4632f06a48"
        );
        assert_eq!(
            sha1_java("jeb_"),
            "-7c9d5b0044c130109a5d7b5fb5c317c02b4e28c1"
        );
        assert_eq!(
            sha1_java("simon"),
            "88e16a1019277b15d58faf0541e11910eb756f6"
        );
    }

    #[test]
    fn offline_uuid_matches_vanilla() {
        // UUIDUtil.createOfflinePlayerUUID("Notch").
        assert_eq!(
            crate::codec::uuid_to_string(offline_uuid("Notch")),
            "b50ad385-829d-3141-a216-7e7d7539ba7f"
        );
    }
}
