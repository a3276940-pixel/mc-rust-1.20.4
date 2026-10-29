//! Saved servers (`servers.dat`, same NBT layout as vanilla so the file can be copied over)
//! and background status pings.

use mc_assets::Image;
use mc_protocol::json::Json;
use mc_protocol::nbt::{self, Nbt};
use mc_protocol::Reader;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerEntry {
    pub name: String,
    pub ip: String,
}

pub fn load(path: &Path) -> Vec<ServerEntry> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let Ok((_, root)) = nbt::read_named(&mut Reader::new(&bytes)) else {
        return Vec::new();
    };
    root.get("servers")
        .and_then(Nbt::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(|s| {
            Some(ServerEntry {
                name: s
                    .get("name")
                    .and_then(Nbt::as_str)
                    .unwrap_or("Minecraft Server")
                    .to_owned(),
                ip: s.get("ip")?.as_str()?.to_owned(),
            })
        })
        .collect()
}

pub fn save(path: &Path, servers: &[ServerEntry]) -> std::io::Result<()> {
    let list = servers
        .iter()
        .map(|s| {
            Nbt::Compound(vec![
                ("ip".into(), Nbt::String(s.ip.clone())),
                ("name".into(), Nbt::String(s.name.clone())),
            ])
        })
        .collect();
    let root = Nbt::Compound(vec![("servers".into(), Nbt::List(10, list))]);
    let mut out = Vec::new();
    nbt::write_named(&mut out, "", &root);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Write-then-rename so a crash never leaves a truncated list.
    let tmp = path.with_extension("dat_tmp");
    std::fs::write(&tmp, out)?;
    std::fs::rename(tmp, path)
}

#[derive(Clone, Debug)]
pub enum PingState {
    Pinging,
    Done {
        motd: String,
        online: i64,
        max: i64,
        version: String,
        protocol: i32,
        ping_ms: u32,
    },
    Failed(String),
}

pub struct PingResult {
    pub index: usize,
    pub generation: u64,
    pub state: PingState,
    pub favicon: Option<Image>,
}

pub struct Pinger {
    tx: Sender<PingResult>,
    pub rx: Receiver<PingResult>,
}

impl Default for Pinger {
    fn default() -> Self {
        let (tx, rx) = channel();
        Pinger { tx, rx }
    }
}

impl Pinger {
    /// Ping on a background thread; the result arrives on `rx`.
    pub fn ping(&self, index: usize, generation: u64, address: &str) {
        let tx = self.tx.clone();
        let address = address.to_owned();
        std::thread::spawn(move || {
            let (state, favicon) = match mc_client::parse_address(&address) {
                Err(e) => (PingState::Failed(e), None),
                Ok((host, port)) => {
                    match mc_client::query_status(&host, port, Duration::from_secs(5)) {
                        Ok(s) => {
                            let favicon = Json::parse(&s.json)
                                .ok()
                                .and_then(|j| {
                                    j.get("favicon").and_then(Json::as_str).map(str::to_owned)
                                })
                                .and_then(|f| decode_favicon(&f));
                            (
                                PingState::Done {
                                    motd: s.motd,
                                    online: s.online,
                                    max: s.max,
                                    version: s.version_name,
                                    protocol: s.protocol,
                                    ping_ms: s.ping.as_millis() as u32,
                                },
                                favicon,
                            )
                        }
                        Err(e) => (PingState::Failed(e.to_string()), None),
                    }
                }
            };
            let _ = tx.send(PingResult {
                index,
                generation,
                state,
                favicon,
            });
        });
    }
}

/// `data:image/png;base64,...` -> image.
pub fn decode_favicon(s: &str) -> Option<Image> {
    let b64 = s.strip_prefix("data:image/png;base64,")?;
    mc_assets::png::decode(&base64_decode(b64)?).ok()
}

pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' => continue,
            _ => return None,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

pub fn servers_path(data_dir: &Path) -> PathBuf {
    data_dir.join("servers.dat")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64() {
        assert_eq!(base64_decode("aGVsbG8gd29ybGQ=").unwrap(), b"hello world");
        assert_eq!(base64_decode("TWFu").unwrap(), b"Man");
        assert!(base64_decode("@@").is_none());
    }

    #[test]
    fn save_and_load() {
        let dir = std::env::temp_dir().join(format!("mcrs-servers-{}", std::process::id()));
        let path = servers_path(&dir);
        let list = vec![
            ServerEntry {
                name: "Local".into(),
                ip: "127.0.0.1:25565".into(),
            },
            ServerEntry {
                name: "Сервер".into(),
                ip: "example.org".into(),
            },
        ];
        save(&path, &list).unwrap();
        assert_eq!(load(&path), list);
        std::fs::remove_dir_all(&dir).ok();
    }
}
