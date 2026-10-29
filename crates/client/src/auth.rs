//! Accounts and the online-mode session join.
//!
//! Microsoft sign-in is deliberately not implemented (see docs/STEP1.md): it is unreachable for
//! the primary user's network. An `Online` account can still be constructed from a token obtained
//! elsewhere, and the join request goes through the platform's HTTP client.

use mc_platform::{HttpClient, HttpRequest};
use mc_protocol::crypto::offline_uuid;
use mc_protocol::json::Json;

#[derive(Clone)]
pub enum Account {
    /// No authentication; works on servers with `online-mode=false` (and most Rust servers).
    Offline { name: String },
    /// Pre-obtained Minecraft services token.
    Online {
        name: String,
        uuid: u128,
        access_token: String,
    },
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the token.
        match self {
            Account::Offline { name } => write!(f, "Offline({name})"),
            Account::Online { name, .. } => write!(f, "Online({name})"),
        }
    }
}

impl Account {
    pub fn offline(name: &str) -> Self {
        Account::Offline {
            name: name.to_owned(),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Account::Offline { name } | Account::Online { name, .. } => name,
        }
    }

    pub fn uuid(&self) -> u128 {
        match self {
            Account::Offline { name } => offline_uuid(name),
            Account::Online { uuid, .. } => *uuid,
        }
    }
}

/// Valid Java Edition usernames: 3-16 chars of [A-Za-z0-9_]. Vanilla offline servers accept
/// anything up to 16 chars, but other clients and plugins assume this set.
pub fn validate_username(name: &str) -> Result<(), String> {
    if !(3..=16).contains(&name.len()) {
        return Err("username must be 3-16 characters".into());
    }
    if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err("username may only contain letters, digits and _".into());
    }
    Ok(())
}

pub const SESSION_JOIN_URL: &str = "https://sessionserver.mojang.com/session/minecraft/join";

/// Tell Mojang's session server we are joining a server identified by `server_hash`.
pub fn join_server(
    http: &dyn HttpClient,
    access_token: &str,
    uuid: u128,
    server_hash: &str,
) -> Result<(), String> {
    let body = Json::Object(vec![
        ("accessToken".into(), Json::String(access_token.into())),
        (
            "selectedProfile".into(),
            Json::String(format!("{uuid:032x}")),
        ),
        ("serverId".into(), Json::String(server_hash.into())),
    ])
    .to_string();
    let resp = http.send(&HttpRequest::post(
        SESSION_JOIN_URL,
        "application/json",
        body,
    ))?;
    match resp.status {
        200..=299 => Ok(()),
        s => Err(format!("session server returned HTTP {s}: {}", resp.text())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usernames() {
        assert!(validate_username("Steve").is_ok());
        assert!(validate_username("a_b_c_123").is_ok());
        assert!(validate_username("ab").is_err());
        assert!(validate_username("this_name_is_too_long").is_err());
        assert!(validate_username("bad name").is_err());
    }

    #[test]
    fn debug_hides_token() {
        let a = Account::Online {
            name: "x".into(),
            uuid: 1,
            access_token: "secret".into(),
        };
        assert!(!format!("{a:?}").contains("secret"));
    }
}
