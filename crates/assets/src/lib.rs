//! Runtime access to the user's own Minecraft 1.20.4 client jar. Nothing from Mojang is
//! bundled: every texture, font and string is read from the jar the user supplies, plus
//! optionally their `.minecraft/assets` folder (for files vanilla downloads separately, such
//! as the title-screen panorama).

pub mod download;
pub mod font;
pub mod gamedir;
pub mod lang;
pub mod png;
pub mod zip;

use mc_protocol::json::Json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub use font::Font;
pub use lang::Lang;
pub use png::Image;

/// `.minecraft/assets`: an index file mapping resource paths to content-addressed objects.
struct ObjectStore {
    root: PathBuf,
    hashes: HashMap<String, String>,
}

impl ObjectStore {
    fn open(root: &Path, index: &str) -> Option<ObjectStore> {
        let text =
            std::fs::read_to_string(root.join("indexes").join(format!("{index}.json"))).ok()?;
        let json = Json::parse(&text).ok()?;
        let Some(Json::Object(objects)) = json.get("objects") else {
            return None;
        };
        let hashes = objects
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), v.get("hash")?.as_str()?.to_owned())))
            .collect();
        Some(ObjectStore {
            root: root.to_owned(),
            hashes,
        })
    }

    fn read(&self, resource: &str) -> Option<Vec<u8>> {
        let h = self.hashes.get(resource)?;
        std::fs::read(self.root.join("objects").join(&h[..2]).join(h)).ok()
    }
}

pub struct Assets {
    jar: zip::Zip,
    /// Downloaded objects; re-read when a download brings the index.
    objects: std::sync::RwLock<Option<ObjectStore>>,
}

/// Asset index used by 1.20.4.
pub const ASSET_INDEX: &str = "12";

/// Nine-slice scaling from a sprite's `.mcmeta`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NineSlice {
    pub width: u32,
    pub height: u32,
    pub border: u32,
}

impl Assets {
    /// Open the client jar. Fails early if it doesn't look like a 1.20.x client.
    pub fn open(jar: &Path, assets_dir: Option<&Path>) -> Result<Assets, String> {
        let jar = zip::Zip::open(jar).map_err(|e| format!("{}: {e}", jar.display()))?;
        if !jar.contains("assets/minecraft/lang/en_us.json")
            || !jar.contains("assets/minecraft/textures/gui/sprites/widget/button.png")
        {
            return Err("this jar is not a Minecraft 1.20.x client (missing GUI assets)".into());
        }
        let objects = assets_dir.and_then(|d| ObjectStore::open(d, ASSET_INDEX));
        Ok(Assets {
            jar,
            objects: std::sync::RwLock::new(objects),
        })
    }

    pub fn has_object_store(&self) -> bool {
        self.objects.read().unwrap().is_some()
    }

    /// Use the objects in `dir` (after a download wrote its index).
    pub fn reload_objects(&self, dir: &Path) {
        if let Some(o) = ObjectStore::open(dir, ASSET_INDEX) {
            *self.objects.write().unwrap() = Some(o);
        }
    }

    /// A downloaded resource by its index name, e.g. `minecraft/sounds.json`.
    pub fn object(&self, resource: &str) -> Option<Vec<u8>> {
        self.objects.read().unwrap().as_ref()?.read(resource)
    }

    /// Raw file from the jar (`assets/minecraft/...`).
    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.jar.read(path).ok()
    }

    /// Texture by short name, e.g. `gui/sprites/widget/button`.
    pub fn texture(&self, name: &str) -> Option<Image> {
        let path = format!("assets/minecraft/textures/{name}.png");
        let from_jar = self.read(&path).and_then(|b| png::decode(&b).ok());
        // The jar ships tiny placeholders for downloaded textures (the panorama is 1x1).
        if from_jar.as_ref().is_some_and(|i| i.width > 4) {
            return from_jar;
        }
        let from_objects = self
            .object(&format!("minecraft/textures/{name}.png"))
            .and_then(|b| png::decode(&b).ok());
        from_objects.or(from_jar)
    }

    /// True if `name` is only a placeholder (and no downloaded replacement is available).
    pub fn is_placeholder(&self, name: &str) -> bool {
        !matches!(self.texture(name), Some(i) if i.width > 4)
    }

    pub fn nine_slice(&self, name: &str) -> Option<NineSlice> {
        let bytes = self.read(&format!("assets/minecraft/textures/{name}.png.mcmeta"))?;
        let json = Json::parse(&String::from_utf8_lossy(&bytes)).ok()?;
        let s = json.get("gui")?.get("scaling")?;
        if s.get("type")?.as_str()? != "nine_slice" {
            return None;
        }
        let n = |k: &str| s.get(k).and_then(Json::as_f64).map(|v| v as u32);
        Some(NineSlice {
            width: n("width")?,
            height: n("height")?,
            border: n("border")?,
        })
    }

    pub fn lang(&self) -> Result<Lang, String> {
        let bytes = self
            .read("assets/minecraft/lang/en_us.json")
            .ok_or("en_us.json missing")?;
        Lang::parse(&String::from_utf8_lossy(&bytes))
    }

    pub fn font(&self) -> Result<Font, String> {
        Font::load(&|p| self.read(p))
    }

    pub fn splashes(&self) -> Vec<String> {
        self.read("assets/minecraft/texts/splashes.txt")
            .map(|b| {
                String::from_utf8_lossy(&b)
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Default location of the user's 1.20.4 jar on desktop.
pub fn default_jar_path() -> Option<PathBuf> {
    let p = minecraft_dir()?
        .join("versions")
        .join("1.20.4")
        .join("1.20.4.jar");
    p.exists().then_some(p)
}

pub fn minecraft_dir() -> Option<PathBuf> {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return Some(PathBuf::from(appdata).join(".minecraft"));
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let mac = home.join("Library/Application Support/minecraft");
    if mac.exists() {
        return Some(mac);
    }
    Some(home.join(".minecraft"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uses the real jar when present on this machine; skipped otherwise (e.g. in CI).
    #[test]
    fn user_jar_if_present() {
        let Some(jar) = default_jar_path() else {
            eprintln!("no 1.20.4 jar found; skipping");
            return;
        };
        let a = Assets::open(&jar, None).unwrap();
        let lang = a.lang().unwrap();
        assert_eq!(lang.get("menu.multiplayer"), "Multiplayer");
        let font = a.font().unwrap();
        assert_eq!(font.advance('A'), 6.0);
        assert_eq!(font.advance('i'), 2.0);
        assert_eq!(font.advance(' '), 4.0);
        assert!(font.glyph('Ж').is_some(), "Cyrillic from nonlatin_european");
        let button = a.texture("gui/sprites/widget/button").unwrap();
        assert_eq!((button.width, button.height), (200, 20));
        assert_eq!(
            a.nine_slice("gui/sprites/widget/button"),
            Some(NineSlice {
                width: 200,
                height: 20,
                border: 3
            })
        );
        assert!(a.is_placeholder("gui/title/background/panorama_0"));
        assert!(a.splashes().len() > 100);
    }
}
