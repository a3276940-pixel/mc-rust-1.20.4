//! Physics against a chunk captured from a vanilla server.

use mc_physics::collision::{block_collisions, Aabb, Level};
use mc_physics::{Input, Player};
use mc_world::{World, WorldShape};

fn world() -> World {
    let body = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/vanilla_net_5_-2.bin")).unwrap();
    let mut w = World::new(WorldShape::OVERWORLD, 8);
    w.load_chunk(&body).unwrap();
    w
}

#[test]
fn air_above_terrain_has_no_collision() {
    let w = world();
    let (x, z) = (88, -24);
    let s = Level::block(&w, x, 120, z).unwrap();
    assert!(s.is_air(), "{s:?}");
    let area = Aabb::new([x as f64, 118.0, z as f64], [x as f64 + 1.0, 121.0, z as f64 + 1.0]);
    let mut hits = Vec::new();
    block_collisions(&w, &area, true, |p, s, _| {
        hits.push((p, s));
        true
    });
    assert!(hits.is_empty(), "{hits:?}");
}

#[test]
fn falls_onto_the_terrain() {
    let w = world();
    let mut p = Player::new([88.5, 120.0, -23.5], 0.0, 0.0);
    for _ in 0..200 {
        p.tick(&Input::default(), &w);
    }
    assert!(p.on_ground);
    let ground = (-64..120).rev().find(|&y| !w.block(88, y, -24).collision_shape().is_empty()).unwrap();
    eprintln!("landed at {:?}, highest solid block y {ground} ({})", p.pos, w.block(88, ground, -24).name());
    assert!(p.pos[1] > ground as f64 && p.pos[1] <= ground as f64 + 1.5);
}
