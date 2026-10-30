//! Downloads the files vanilla keeps outside the jar (the title panorama, sounds, languages)
//! from Mojang's asset servers into an `assets/` folder laid out like `.minecraft/assets`,
//! as every launcher does. Each object is checked against its SHA-1 before it is kept.
//!
//! Only what this client uses is fetched: the panorama, `sounds.json` and the sounds (music
//! last, being the largest). Other languages, Realms art and the programmer-art pack are not.
//! Objects already in the store (for example a PojavLauncher folder) are not fetched again.

use mc_platform::{HttpClient, HttpRequest};
use mc_protocol::crypto::digest::Sha1;
use mc_protocol::json::Json;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const RESOURCES: &str = "https://resources.download.minecraft.net";
const VERSION: &str = "1.20.4";
const WORKERS: usize = 6;

/// What a download has done so far, shared with the thread doing it.
#[derive(Default)]
pub struct Progress {
    /// The index is on disk (objects can be looked up).
    pub index_ready: AtomicBool,
    /// The six panorama faces are on disk.
    pub panorama_ready: AtomicBool,
    pub done: AtomicUsize,
    pub total: AtomicUsize,
    pub finished: AtomicBool,
    pub error: Mutex<Option<String>>,
}

impl Progress {
    pub fn fraction(&self) -> f32 {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 {
            return 0.0;
        }
        self.done.load(Ordering::Relaxed) as f32 / total as f32
    }
}

/// Start downloading into `root` on background threads.
pub fn start(root: PathBuf, http: Arc<dyn HttpClient>) -> Arc<Progress> {
    let progress = Arc::new(Progress::default());
    let p = progress.clone();
    std::thread::Builder::new()
        .name("asset download".into())
        .spawn(move || {
            if let Err(e) = run(&root, &*http, &p) {
                *p.error.lock().unwrap() = Some(e);
            }
            p.finished.store(true, Ordering::Release);
        })
        .expect("spawn asset download");
    progress
}

fn get(http: &dyn HttpClient, url: &str) -> Result<Vec<u8>, String> {
    let r = http.send(&HttpRequest::get(url))?;
    if r.status / 100 != 2 {
        return Err(format!("{url}: HTTP {}", r.status));
    }
    Ok(r.body)
}

fn get_json(http: &dyn HttpClient, url: &str) -> Result<Json, String> {
    let body = get(http, url)?;
    Json::parse(&String::from_utf8_lossy(&body)).map_err(|e| format!("{url}: {e:?}"))
}

pub fn sha1_hex(data: &[u8]) -> String {
    let mut h = Sha1::new();
    h.update(data);
    h.finish().iter().map(|b| format!("{b:02x}")).collect()
}

/// Write through a temporary name so a half-written file is never taken for a whole one.
fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("part");
    std::fs::write(&tmp, data).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The asset index for 1.20.4, fetched once.
fn index(root: &Path, http: &dyn HttpClient) -> Result<Json, String> {
    let path = root
        .join("indexes")
        .join(format!("{}.json", crate::ASSET_INDEX));
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(j) = Json::parse(&text) {
            return Ok(j);
        }
    }
    let manifest = get_json(http, MANIFEST)?;
    let version_url = manifest
        .get("versions")
        .and_then(Json::as_array)
        .and_then(|v| {
            v.iter()
                .find(|v| v.get("id").and_then(Json::as_str) == Some(VERSION))
        })
        .and_then(|v| v.get("url")?.as_str())
        .ok_or("1.20.4 is missing from the version manifest")?
        .to_owned();
    let version = get_json(http, &version_url)?;
    let ai = version.get("assetIndex").ok_or("no assetIndex")?;
    let url = ai.get("url").and_then(Json::as_str).ok_or("no index url")?;
    let sha = ai.get("sha1").and_then(Json::as_str).unwrap_or("");
    let body = get(http, url)?;
    if !sha.is_empty() && sha1_hex(&body) != sha {
        return Err("asset index failed its SHA-1 check".into());
    }
    write_atomic(&path, &body)?;
    Json::parse(&String::from_utf8_lossy(&body)).map_err(|e| format!("asset index: {e:?}"))
}

/// Download priority, lower first; `None` for files this client never reads.
fn priority(name: &str) -> Option<u8> {
    if name.starts_with("minecraft/textures/gui/title/background/") {
        Some(0)
    } else if name == "minecraft/sounds.json" {
        Some(1)
    } else if name.starts_with("minecraft/sounds/music/")
        || name.starts_with("minecraft/sounds/records/")
    {
        Some(3)
    } else if name.starts_with("minecraft/sounds/") {
        Some(2)
    } else {
        None
    }
}

fn object_path(root: &Path, hash: &str) -> PathBuf {
    root.join("objects").join(&hash[..2]).join(hash)
}

fn run(root: &Path, http: &dyn HttpClient, p: &Progress) -> Result<(), String> {
    let idx = index(root, http)?;
    p.index_ready.store(true, Ordering::Release);
    let Some(Json::Object(objects)) = idx.get("objects") else {
        return Err("asset index has no objects".into());
    };
    let mut todo: Vec<(u8, String, String, u64)> = objects
        .iter()
        .filter_map(|(name, v)| {
            let hash = v.get("hash")?.as_str()?.to_owned();
            let size = v.get("size").and_then(Json::as_f64).unwrap_or(0.0) as u64;
            Some((priority(name)?, name.clone(), hash, size))
        })
        .collect();
    todo.sort();
    p.total.store(todo.len(), Ordering::Relaxed);
    // Objects already present with the right size count as done (vanilla checks the same way).
    let mut missing = Vec::new();
    for (prio, name, hash, size) in todo {
        let have = std::fs::metadata(object_path(root, &hash)).is_ok_and(|m| m.len() == size);
        if have {
            p.done.fetch_add(1, Ordering::Relaxed);
        } else {
            missing.push((prio, name, hash));
        }
    }
    let panorama_left = AtomicUsize::new(missing.iter().filter(|m| m.0 == 0).count());
    if panorama_left.load(Ordering::Relaxed) == 0 {
        p.panorama_ready.store(true, Ordering::Release);
    }
    let next = AtomicUsize::new(0);
    let failures = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..WORKERS {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some((prio, name, hash)) = missing.get(i) else {
                    break;
                };
                let url = format!("{RESOURCES}/{}/{hash}", &hash[..2]);
                let result = get(http, &url).and_then(|body| {
                    if sha1_hex(&body) != *hash {
                        return Err(format!("{name}: SHA-1 mismatch"));
                    }
                    write_atomic(&object_path(root, hash), &body)
                });
                match result {
                    Ok(()) => {
                        p.done.fetch_add(1, Ordering::Relaxed);
                        if *prio == 0 && panorama_left.fetch_sub(1, Ordering::AcqRel) == 1 {
                            p.panorama_ready.store(true, Ordering::Release);
                        }
                    }
                    Err(e) => failures.lock().unwrap().push(e),
                }
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    if let Some(first) = failures.first() {
        return Err(format!("{} files failed, first: {first}", failures.len()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panorama_first_music_last() {
        let mut v = [
            "minecraft/sounds/music/game/calm1.ogg",
            "minecraft/sounds/mob/cow/say1.ogg",
            "minecraft/textures/gui/title/background/panorama_0.png",
        ];
        v.sort_by_key(|n| priority(n));
        assert_eq!(
            v[0],
            "minecraft/textures/gui/title/background/panorama_0.png"
        );
        assert_eq!(v[2], "minecraft/sounds/music/game/calm1.ogg");
        // Files this client never reads are skipped.
        assert_eq!(priority("minecraft/lang/de_de.json"), None);
        assert_eq!(priority("realms/textures/x.png"), None);
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
    }
}
