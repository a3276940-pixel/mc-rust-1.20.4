//! Compares chunks decoded from captured network packets against the same chunks as the vanilla
//! 1.20.4 server saved them to disk (Anvil format: block states by *name* + properties).
//! That checks palette decoding, bit packing, section order, the state-id registry, biomes and
//! light against an independent source of truth.
//!
//! Fixtures: `testdata/vanilla_net_X_Z.bin` (Chunk Data body from `mcc join --dump-chunks`) and
//! `testdata/vanilla_disk_X_Z.zlib` (the chunk's zlib payload cut from `world/region/r.0.-1.mca`
//! after `save-all flush` + `stop`, ~30 s after capture).

use mc_protocol::nbt::{self, Nbt};
use mc_protocol::Reader;
use mc_world::{BlockState, Chunk, WorldShape};
use std::collections::HashMap;

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../testdata/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn disk_chunk(name: &str) -> Nbt {
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&fixture(name)).unwrap();
    nbt::read_named(&mut Reader::new(&raw)).unwrap().1
}

/// Unpack an Anvil long array: entries don't span longs; `bits` per entry.
fn unpack(data: Option<&Nbt>, len: usize, bits: usize) -> Vec<usize> {
    let Some(Nbt::LongArray(longs)) = data else {
        return vec![0; len];
    };
    let per = 64 / bits;
    (0..len)
        .map(|i| ((longs[i / per] as u64 >> ((i % per) * bits)) & ((1 << bits) - 1)) as usize)
        .collect()
}

fn bits_for(palette_len: usize, min: usize) -> usize {
    let b = (usize::BITS - (palette_len.max(1) - 1).leading_zeros()) as usize;
    b.max(min)
}

struct Report {
    blocks_checked: usize,
    block_mismatches: Vec<String>,
    biome_cells: usize,
    light_arrays: usize,
}

fn compare(x: i32, z: i32) -> Report {
    let net = Chunk::parse(
        &fixture(&format!("vanilla_net_{x}_{z}.bin")),
        WorldShape::OVERWORLD,
    )
    .unwrap();
    let disk = disk_chunk(&format!("vanilla_disk_{x}_{z}.zlib"));
    assert_eq!((net.x, net.z), (x, z));
    assert_eq!(disk.get("xPos").and_then(Nbt::as_i64), Some(x as i64));
    assert_eq!(disk.get("zPos").and_then(Nbt::as_i64), Some(z as i64));
    assert_eq!(
        disk.get("Status").and_then(Nbt::as_str),
        Some("minecraft:full")
    );

    let mut r = Report {
        blocks_checked: 0,
        block_mismatches: Vec::new(),
        biome_cells: 0,
        light_arrays: 0,
    };
    // Biome ids are registry-order dependent, so require a consistent name <-> id mapping.
    let mut biome_map: HashMap<String, u32> = HashMap::new();

    for sec in disk.get("sections").and_then(Nbt::as_list).unwrap() {
        let sy = sec.get("Y").and_then(Nbt::as_i64).unwrap() as i32;
        if !(-4..20).contains(&sy) {
            continue; // light-only border sections
        }
        let states = sec.get("block_states").unwrap();
        let palette: Vec<BlockState> = states
            .get("palette")
            .and_then(Nbt::as_list)
            .unwrap()
            .iter()
            .map(|e| {
                let name = e.get("Name").and_then(Nbt::as_str).unwrap();
                let props: Vec<(&str, &str)> = e
                    .get("Properties")
                    .and_then(Nbt::as_compound)
                    .unwrap_or_default()
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_str().unwrap()))
                    .collect();
                BlockState::from_name(name, &props)
                    .unwrap_or_else(|| panic!("unknown state {name} {props:?}"))
            })
            .collect();
        let idx = unpack(states.get("data"), 4096, bits_for(palette.len(), 4));
        for (i, pi) in idx.iter().enumerate() {
            let (lx, lz, ly) = (i & 15, (i >> 4) & 15, i >> 8);
            let y = sy * 16 + ly as i32;
            let expected = palette[*pi];
            let got = net.block(lx, y, lz);
            r.blocks_checked += 1;
            if got != expected {
                r.block_mismatches
                    .push(format!("{lx},{y},{lz}: net {got} disk {expected}"));
            }
        }

        let biomes = sec.get("biomes").unwrap();
        let bpal: Vec<&str> = biomes
            .get("palette")
            .and_then(Nbt::as_list)
            .unwrap()
            .iter()
            .map(|b| b.as_str().unwrap())
            .collect();
        let bidx = unpack(biomes.get("data"), 64, bits_for(bpal.len(), 1));
        for (i, pi) in bidx.iter().enumerate() {
            let (cx, cz, cy) = (i & 3, (i >> 2) & 3, i >> 4);
            let got = net.biome(cx * 4, sy * 16 + cy as i32 * 4, cz * 4);
            let id = *biome_map.entry(bpal[*pi].to_owned()).or_insert(got);
            assert_eq!(id, got, "biome {} maps to two ids", bpal[*pi]);
            r.biome_cells += 1;
        }

        // Light: compare where the save file has an array.
        for (key, arrays) in [
            ("SkyLight", &net.sky_light),
            ("BlockLight", &net.block_light),
        ] {
            if let Some(Nbt::ByteArray(disk_light)) = sec.get(key) {
                let slot = (sy + 4 + 1) as usize;
                let net_light = arrays[slot]
                    .as_ref()
                    .unwrap_or_else(|| panic!("{key} missing in net section {sy}"));
                let disk_bytes: Vec<u8> = disk_light.iter().map(|b| *b as u8).collect();
                assert_eq!(&net_light[..], &disk_bytes[..], "{key} section {sy}");
                r.light_arrays += 1;
            }
        }
    }
    let ids: std::collections::HashSet<u32> = biome_map.values().copied().collect();
    assert_eq!(ids.len(), biome_map.len(), "two biome names share an id");
    r
}

// The save happened ~30 s after the capture and the world kept ticking, so a couple of blocks
// legitimately changed in between. They are listed exactly; anything else fails.

#[test]
fn chunk_5_minus_2_matches_save_file() {
    let r = compare(5, -2);
    assert_eq!(r.blocks_checked, 24 * 4096);
    // An amethyst bud grew one stage (random tick).
    let expected = ["2,30,6: net minecraft:small_amethyst_bud[facing=west,waterlogged=false] disk minecraft:medium_amethyst_bud[facing=west,waterlogged=false]"];
    assert_eq!(r.block_mismatches, expected);
    assert_eq!(r.biome_cells, 24 * 64);
    assert!(
        r.light_arrays > 10,
        "only {} light arrays compared",
        r.light_arrays
    );
}

#[test]
fn chunk_7_minus_1_matches_save_file() {
    let r = compare(7, -1);
    // A floating clay block was removed (an enderman picking it up is the likely cause).
    assert_eq!(
        r.block_mismatches,
        ["12,105,1: net minecraft:clay disk minecraft:air"]
    );
    assert_eq!(r.light_arrays, 8);
}

#[test]
fn block_and_light_queries_on_real_chunk() {
    let c = Chunk::parse(&fixture("vanilla_net_5_-2.bin"), WorldShape::OVERWORLD).unwrap();
    // Bottom of the world is bedrock everywhere; the top is open sky at full light.
    for (x, z) in [(0, 0), (15, 15), (7, 3)] {
        assert_eq!(c.block(x, -64, z).name(), "bedrock");
        assert!(c.block(x, 319, z).is_air());
        assert_eq!(c.sky_light(x, 319, z), 15);
        assert!(c.block(x, 400, z).is_air(), "above the world is air");
    }
}
