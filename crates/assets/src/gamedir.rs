//! Finding an existing Minecraft installation in a folder the user picked: a PC-style
//! `.minecraft`, a PojavLauncher / Amethyst home (`controlmap/`, `instances/<name>/`), or one
//! of its game folders. What is found there is used in place (the 1.20.4 jar, the assets
//! store, the control layouts, the server list), so nothing already on the device is
//! downloaded again.

use std::path::{Path, PathBuf};

/// What a folder holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GameDir {
    /// The game folder (holding `versions/`, `assets/`, `saves/`).
    pub root: PathBuf,
    pub jar: Option<PathBuf>,
    /// An assets store with the 1.20.4 index (`indexes/12.json`).
    pub assets: Option<PathBuf>,
    /// Pojav control layouts (`controlmap/`).
    pub controlmap: Option<PathBuf>,
    pub servers: Option<PathBuf>,
    /// World folder names in `saves/`.
    pub saves: Vec<String>,
}

fn is_dir(p: &Path) -> bool {
    p.is_dir()
}

/// The 1.20.4 client jar of a game folder: vanilla's place, or any version folder whose jar
/// is 1.20.4 (Fabric and other loaders keep the vanilla jar under `versions/1.20.4`).
fn find_jar(game: &Path) -> Option<PathBuf> {
    let vanilla = game.join("versions").join("1.20.4").join("1.20.4.jar");
    if vanilla.is_file() {
        return Some(vanilla);
    }
    let mut found: Vec<PathBuf> = std::fs::read_dir(game.join("versions"))
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|d| {
            d.file_name()
                .is_some_and(|n| n.to_string_lossy().contains("1.20.4"))
        })
        .filter_map(|d| {
            let name = d.file_name()?.to_owned();
            let jar = d.join(Path::new(&name).with_extension("jar"));
            jar.is_file().then_some(jar)
        })
        .collect();
    found.sort();
    found.into_iter().next()
}

fn game_info(game: &Path) -> GameDir {
    let assets = game.join("assets");
    let saves = std::fs::read_dir(game.join("saves"))
        .map(|rd| {
            let mut v: Vec<String> = rd
                .filter_map(|e| e.ok())
                .filter(|e| e.path().join("level.dat").is_file())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            v.sort();
            v
        })
        .unwrap_or_default();
    let servers = game.join("servers.dat");
    GameDir {
        root: game.to_owned(),
        jar: find_jar(game),
        assets: assets
            .join("indexes")
            .join(format!("{}.json", crate::ASSET_INDEX))
            .is_file()
            .then_some(assets),
        controlmap: None,
        servers: servers.is_file().then_some(servers),
        saves,
    }
}

/// Look through `picked` for a game folder, preferring one with the 1.20.4 jar.
pub fn scan(picked: &Path) -> GameDir {
    let mut candidates = vec![picked.to_owned()];
    for sub in [".minecraft", "minecraft", "game"] {
        let p = picked.join(sub);
        if is_dir(&p) {
            candidates.push(p);
        }
    }
    // Amethyst: instances/<name>, the selected one usually being "default".
    if let Ok(rd) = std::fs::read_dir(picked.join("instances")) {
        let mut inst: Vec<PathBuf> = rd
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| is_dir(p))
            .collect();
        inst.sort_by_key(|p| p.file_name().map_or(true, |n| n != "default"));
        candidates.extend(inst);
    }
    let infos: Vec<GameDir> = candidates.iter().map(|c| game_info(c)).collect();
    let score = |g: &GameDir| {
        (g.jar.is_some() as u8) * 4 + (g.assets.is_some() as u8) * 2 + !g.saves.is_empty() as u8
    };
    let mut best = infos
        .iter()
        .max_by_key(|g| score(g))
        .cloned()
        .unwrap_or_default();
    if score(&best) == 0 {
        best.root = picked.to_owned();
    }
    // Control layouts live in the launcher's home, above `instances/`.
    let mut homes = vec![picked.to_owned(), best.root.clone()];
    if let Some(home) = best.root.parent().and_then(Path::parent) {
        homes.push(home.to_owned());
    }
    best.controlmap = homes
        .into_iter()
        .map(|h| h.join("controlmap"))
        .find(|c| is_dir(c));
    best
}

impl GameDir {
    /// One line per finding, for the launcher.
    pub fn summary(&self) -> String {
        let mut lines = Vec::new();
        lines.push(match &self.jar {
            Some(j) => format!("✓ 1.20.4 jar: {}", j.display()),
            None => "✗ No 1.20.4 jar in this folder (versions/1.20.4/1.20.4.jar)".into(),
        });
        if let Some(a) = &self.assets {
            let n = std::fs::read_dir(a.join("objects"))
                .map(|rd| {
                    rd.filter_map(|e| e.ok())
                        .filter_map(|e| std::fs::read_dir(e.path()).ok())
                        .map(|d| d.count())
                        .sum::<usize>()
                })
                .unwrap_or(0);
            lines.push(format!(
                "✓ Assets: {n} files (only missing sounds are downloaded)"
            ));
        } else {
            lines
                .push("• No 1.20.4 assets here: sounds and the panorama will be downloaded".into());
        }
        if let Some(c) = &self.controlmap {
            let n = std::fs::read_dir(c)
                .map(|rd| {
                    rd.filter_map(|e| e.ok())
                        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
                        .count()
                })
                .unwrap_or(0);
            lines.push(format!("✓ Control layouts: {n}"));
        }
        if self.servers.is_some() {
            lines.push("✓ Server list".into());
        }
        if !self.saves.is_empty() {
            lines.push(format!("✓ Worlds: {}", self.saves.join(", ")));
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    #[test]
    fn finds_an_amethyst_home() {
        let root = std::env::temp_dir().join(format!("mcrs-gamedir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let game = root.join("instances").join("default");
        touch(&game.join("versions/1.20.4/1.20.4.jar"));
        touch(&game.join("assets/indexes/12.json"));
        touch(&game.join("saves/World 1/level.dat"));
        touch(&game.join("servers.dat"));
        touch(&root.join("controlmap/default.json"));
        touch(&root.join("instances/other/saves/Old/level.dat"));
        let g = scan(&root);
        assert_eq!(g.root, game);
        assert_eq!(g.jar, Some(game.join("versions/1.20.4/1.20.4.jar")));
        assert_eq!(g.assets, Some(game.join("assets")));
        assert_eq!(g.controlmap, Some(root.join("controlmap")));
        assert_eq!(g.saves, vec!["World 1".to_owned()]);
        // Picking the game folder itself finds the layouts two levels up.
        assert_eq!(scan(&game).controlmap, Some(root.join("controlmap")));
        std::fs::remove_dir_all(&root).ok();
    }
}
