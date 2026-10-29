//! Bakes every 1.20.4 block state from the user's jar and meshes a captured vanilla chunk.
//! Skipped when no jar is installed (e.g. in CI).

use mc_assets::Assets;
use mc_mesh::atlas::Layer;
use mc_mesh::models::{Dir, Fluid};
use mc_mesh::{mesher, BlockModels};
use mc_world::{BiomeClimate, BlockState, World, WorldShape};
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

    let all = (1 << 6) - 1;
    assert_eq!(m.occludes[state("stone")], all);
    assert_eq!(m.occludes[state("grass_block")], all);
    assert_eq!(
        m.occludes[state("oak_leaves")],
        0,
        "leaves are cutout and never cull"
    );
    assert_eq!(m.occludes[state("glass")], 0);
    assert_eq!(m.states[state("stone")].quads.len(), 6);
    assert!(m.states[state("air")].quads.is_empty());
    assert_eq!(m.states[state("water")].fluid, Some((Fluid::Water, 0)));
    let glass = m.states[state("glass")].quads[0].sprite as usize;
    assert_eq!(m.atlas.layers[glass], Layer::Cutout);
    // Bottom half-slab occludes only downwards.
    let slab = BlockState::from_name("oak_slab", &[("type", "bottom")])
        .unwrap()
        .0 as usize;
    assert_eq!(m.occludes[slab], Dir::Down.bit());

    // Mesh every section of the captured chunk (neighbours absent, so borders are drawn).
    let body = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../testdata/vanilla_net_5_-2.bin"
    ))
    .unwrap();
    let mut world = World::new(WorldShape::OVERWORLD, 8);
    world.load_chunk(&body).unwrap();
    let colors = m.biome_colors(&vec![BiomeClimate::default(); 64]);
    let t = Instant::now();
    let mut quads = [0usize; 3];
    let mut faces = [0usize; 2];
    let mut sections = 0;
    for sy in -4..20 {
        if world.section_empty(5, sy, -2) {
            continue;
        }
        let n = world.neighborhood(5, sy, -2).unwrap();
        let mesh = mesher::mesh_section(&m, &n, &colors, (5, sy, -2));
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
    let bytes = faces.iter().sum::<usize>() * 12 + quads.iter().sum::<usize>() * 64;
    eprintln!(
        "meshed {sections} sections in {dt:?}: merged faces solid {} cutout {}; other quads solid {} cutout {} translucent {}; {} KiB",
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
