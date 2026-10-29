//! Bakes every 1.20.4 block state from the user's jar and meshes a captured vanilla chunk.
//! Skipped when no jar is installed (e.g. in CI).

use mc_assets::Assets;
use mc_mesh::atlas::Layer;
use mc_mesh::mesher::MeshEnv;
use mc_mesh::{mesher, BlockModels};
use mc_world::store::{BORDER, BQ, N};
use mc_world::{BiomeClimate, BlockState, Neighborhood, World, WorldShape};
use std::time::Instant;

fn models() -> Option<BlockModels> {
    let jar = mc_assets::default_jar_path()?;
    let assets = Assets::open(&jar, None).ok()?;
    Some(BlockModels::load(&assets))
}

fn state(name: &str) -> usize {
    BlockState::from_name(name, &[]).unwrap().0 as usize
}

#[test]
fn bakes_all_states_and_meshes_a_real_chunk() {
    let Some(m) = models() else {
        eprintln!("no 1.20.4 jar found; skipping");
        return;
    };
    let s = &m.stats;
    eprintln!(
        "baked {} states, {} quads, {} sprites in {:?}; missing models {}, missing textures {} {:?}",
        s.states, s.quads, s.sprites, s.load_time, s.missing_models, s.missing_textures, m.atlas.missing
    );
    assert_eq!(s.states, 26644);
    assert_eq!(s.missing_models, 0, "every referenced model resolves");
    assert_eq!(s.missing_textures, 0, "every referenced texture exists");

    assert_eq!(m.states[state("stone")].first_quads().count(), 6);
    assert_eq!(m.states[state("air")].first_quads().count(), 0);
    // Render layers from ItemBlockRenderTypes.
    assert_eq!(m.layers[state("stone")], Layer::Solid);
    assert_eq!(m.layers[state("glass")], Layer::Cutout);
    assert_eq!(m.layers[state("oak_leaves")], Layer::CutoutMipped);
    assert_eq!(m.layers[state("ice")], Layer::Translucent);
    // The grass block's top comes in four random rotations, picked per position.
    let grass = &m.states[state("grass_block")];
    assert_eq!((grass.parts.len(), grass.parts[0].len()), (1, 4));
    assert!(m.states[state("oak_stairs")].ao);
    // Flowing water and lava keep their 32x32 frames (2x2 atlas cells).
    assert_eq!(m.atlas.sprites[m.water_sprites[1] as usize].span, 2);
    assert_eq!(m.atlas.sprites[m.water_sprites[0] as usize].span, 1);

    // Mesh every section of the captured chunk (neighbours absent, so borders are drawn).
    let body = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../testdata/vanilla_net_5_-2.bin"
    ))
    .unwrap();
    let mut world = World::new(WorldShape::OVERWORLD, 8);
    world.load_chunk(&body).unwrap();
    let env = MeshEnv {
        colors: m.biome_colors(&vec![BiomeClimate::default(); 64]),
        ..MeshEnv::default()
    };
    let t = Instant::now();
    let mut quads = [0usize; 3];
    let mut faces = [0usize; 2];
    let mut sections = 0;
    for sy in -4..20 {
        if world.section_empty(5, sy, -2) {
            continue;
        }
        let n = world.neighborhood(5, sy, -2).unwrap();
        let mesh = mesher::mesh_section(&m, &n, &env, (5, sy, -2));
        for (q, l) in quads.iter_mut().zip(&mesh.quads) {
            assert_eq!(l.len() % 4, 0);
            *q += l.len() / 4;
        }
        for (f, l) in faces.iter_mut().zip(&mesh.faces) {
            *f += l.len();
        }
        sections += 1;
    }
    let dt = t.elapsed();
    let bytes = faces.iter().sum::<usize>() * 20 + quads.iter().sum::<usize>() * 64;
    eprintln!(
        "meshed {sections} sections in {dt:?}: faces solid {} cutout {}; other quads solid {} cutout {} translucent {}; {} KiB",
        faces[0],
        faces[1],
        quads[0],
        quads[1],
        quads[2],
        bytes / 1024
    );
    assert!(sections > 10);
    assert!(faces[0] > 1000, "terrain has solid faces");
}

/// Smooth lighting: a stone floor in full daylight with one stone block on it. The floor's
/// top faces next to the block get darker corners where they touch it, like vanilla's AO.
#[test]
fn ambient_occlusion_darkens_corners_next_to_blocks() {
    let Some(m) = models() else { return };
    let stone = BlockState::from_name("stone", &[]).unwrap().0;
    let mut n = Neighborhood {
        blocks: vec![0; N * N * N],
        sky: vec![15; N * N * N],
        block_light: vec![0; N * N * N],
        biomes: vec![0; BQ * BQ * BQ],
    };
    let b = BORDER as i32;
    let at = |x: i32, y: i32, z: i32| {
        ((((y + b) as usize) * N + (z + b) as usize) * N) + (x + b) as usize
    };
    for z in -b..16 + b {
        for x in -b..16 + b {
            n.blocks[at(x, 0, z)] = stone;
            n.sky[at(x, 0, z)] = 0;
        }
    }
    n.blocks[at(8, 1, 8)] = stone;
    n.sky[at(8, 1, 8)] = 0;
    let env = MeshEnv {
        colors: m.biome_colors(&[BiomeClimate::default()]),
        ..MeshEnv::default()
    };
    let mesh = mesher::mesh_section(&m, &n, &env, (0, 0, 0));
    // The floor top at (7, 0, 8), west of the block: its east corners (x = 8) touch the block.
    // Up faces list corners as (x, z) = (0, 0), (0, 1), (1, 1), (1, 0).
    let up = 1 << 20;
    let face = mesh.faces[0]
        .iter()
        .find(|f| f.0[0] & 0xFFFFFF == 7 | 8 << 8 | up)
        .expect("the floor face next to the block is a single face");
    let bright = face.0[3].to_le_bytes();
    assert!(
        bright[2] < bright[0] && bright[3] < bright[1],
        "corner brightness {bright:?}"
    );
    // Every full face, rotated stone variants included, is a 20-byte face record, not a quad.
    assert!(
        mesh.quads[0].is_empty(),
        "{} solid quads",
        mesh.quads[0].len() / 4
    );
}

#[test]
fn item_icons() {
    let Some(jar) = mc_assets::default_jar_path() else {
        return;
    };
    let assets = Assets::open(&jar, None).unwrap();
    let out = std::env::temp_dir().join("mcrs-icons");
    std::fs::create_dir_all(&out).unwrap();
    for item in [
        "stone",
        "grass_block",
        "oak_planks",
        "oak_stairs",
        "oak_fence",
        "glass",
        "apple",
        "diamond_sword",
        "leather_helmet",
        "oak_leaves",
        "chest",
        "torch",
        "crafting_table",
        "furnace",
    ] {
        let icon = mc_mesh::items::item_icon(&assets, item)
            .unwrap_or_else(|| panic!("no icon for {item}"));
        assert!(
            icon.rgba.chunks(4).any(|p| p[3] > 0),
            "{item} icon is empty"
        );
        std::fs::write(
            out.join(format!("{item}.png")),
            mc_assets::png::encode(&icon),
        )
        .unwrap();
    }
    eprintln!("icons written to {}", out.display());
}
