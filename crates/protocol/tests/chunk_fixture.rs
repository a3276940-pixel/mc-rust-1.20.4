//! Walks the outer layout of captured Chunk Data and Update Light packets (bodies dumped by
//! `mcc join --dump-chunks`). Section/palette decoding is step 2; this pins the envelope
//! and exercises the NBT reader on real server output.

use mc_protocol::nbt::{self, Nbt};
use mc_protocol::Reader;

struct Envelope {
    x: i32,
    z: i32,
    heightmaps: Nbt,
    section_bytes: usize,
    block_entities: usize,
    sky_arrays: usize,
    block_arrays: usize,
}

fn walk(body: &[u8]) -> Envelope {
    let mut r = Reader::new(body);
    let x = r.i32().unwrap();
    let z = r.i32().unwrap();
    let heightmaps = nbt::read_network(&mut r).unwrap().expect("heightmaps");
    let section_bytes = r.byte_array(1 << 21).unwrap().len();
    let block_entities = r.len("block entities", 1 << 16).unwrap();
    for _ in 0..block_entities {
        let _packed_xz = r.u8().unwrap();
        let _y = r.i16().unwrap();
        let _ty = r.varint().unwrap();
        let _data = nbt::read_network(&mut r).unwrap();
    }
    for _ in 0..4 {
        r.bitset().unwrap(); // sky, block, empty sky, empty block masks
    }
    let mut arrays = [0usize; 2];
    for count in &mut arrays {
        *count = r.len("light arrays", 64).unwrap();
        for _ in 0..*count {
            assert_eq!(r.byte_array(4096).unwrap().len(), 2048);
        }
    }
    r.expect_end("chunk").unwrap();
    Envelope {
        x,
        z,
        heightmaps,
        section_bytes,
        block_entities,
        sky_arrays: arrays[0],
        block_arrays: arrays[1],
    }
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../testdata/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

#[test]
fn vanilla_chunk_envelope() {
    let e = walk(&fixture("vanilla_1.20.4_chunk_5_-2.bin"));
    assert_eq!((e.x, e.z), (5, -2));
    // Overworld heightmaps: MOTION_BLOCKING and WORLD_SURFACE as long arrays of 37 longs
    // (256 entries * 9 bits for a 384-block-tall world).
    for key in ["MOTION_BLOCKING", "WORLD_SURFACE"] {
        match e.heightmaps.get(key) {
            Some(Nbt::LongArray(v)) => assert_eq!(v.len(), 37, "{key}"),
            other => panic!("{key}: {other:?}"),
        }
    }
    assert!(e.section_bytes > 1000);
    // 24 sections + 2 border sections = up to 26 light arrays.
    assert!(e.sky_arrays > 0 && e.sky_arrays <= 26);
    assert!(e.block_arrays <= 26);
    let _ = e.block_entities;
}

#[test]
fn mchprs_chunk_envelope() {
    let e = walk(&fixture("mchprs_chunk_0_0.bin"));
    assert_eq!((e.x, e.z), (0, 0));
    assert!(e.section_bytes > 0);
}
