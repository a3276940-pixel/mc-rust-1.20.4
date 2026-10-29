//! Platform-independent client core. The render/input/world modules (later steps) consume
//! `session::Event`s; this crate never touches windowing or GPU APIs.

pub mod auth;
pub mod conn;
pub mod session;

pub use auth::Account;
pub use conn::{query_status, ClientError, ServerStatus};
pub use session::{Event, Session, SessionConfig, Stats, Translator};

/// Split "host[:port]" with the default port 25565. IPv6 literals use "[::1]:25565".
/// SRV records are not resolved (documented limitation).
pub fn parse_address(s: &str) -> Result<(String, u16), String> {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('[') {
        let (host, after) = rest.split_once(']').ok_or("missing ] in IPv6 address")?;
        let port = match after.strip_prefix(':') {
            Some(p) => p.parse().map_err(|_| format!("bad port {p}"))?,
            None if after.is_empty() => 25565,
            None => return Err("junk after ]".into()),
        };
        return Ok((host.to_owned(), port));
    }
    match s.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => Ok((
            h.to_owned(),
            p.parse().map_err(|_| format!("bad port {p}"))?,
        )),
        _ if s.is_empty() => Err("empty address".into()),
        _ => Ok((s.to_owned(), 25565)),
    }
}

#[cfg(test)]
mod tests {
    use super::parse_address;

    #[test]
    fn addresses() {
        assert_eq!(
            parse_address("localhost").unwrap(),
            ("localhost".into(), 25565)
        );
        assert_eq!(
            parse_address("127.0.0.1:25566").unwrap(),
            ("127.0.0.1".into(), 25566)
        );
        assert_eq!(parse_address("[::1]:1").unwrap(), ("::1".into(), 1));
        assert_eq!(parse_address("::1").unwrap(), ("::1".into(), 25565));
        assert!(parse_address("a:b").is_err());
    }
}
