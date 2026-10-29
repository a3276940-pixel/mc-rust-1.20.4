//! Rough throughput of the per-byte hot paths: `cargo run --release -p mc-protocol --example bench`.
//! Uses the captured vanilla chunk packet as payload.

use mc_protocol::crypto::cfb8::Cfb8;
use mc_protocol::{FrameReader, FrameWriter};
use std::time::Instant;

fn main() {
    let chunk = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../testdata/vanilla_1.20.4_chunk_5_-2.bin"
    ))
    .expect("testdata chunk");
    let rounds = 200;
    let mb = (chunk.len() * rounds) as f64 / (1024.0 * 1024.0);

    let mut buf = chunk.clone();
    let mut c = Cfb8::new(&[7; 16]);
    let t = Instant::now();
    for _ in 0..rounds {
        c.decrypt(&mut buf);
    }
    let dt = t.elapsed().as_secs_f64();
    println!("cfb8 decrypt:            {:7.1} MiB/s", mb / dt);

    let mut w = FrameWriter::new();
    w.set_compression(256);
    w.enable_encryption(&[9; 16]);
    let wire: Vec<u8> = (0..rounds).flat_map(|_| w.encode(0x25, &chunk)).collect();
    let mut r = FrameReader::new();
    r.set_compression(256);
    r.enable_encryption(&[9; 16]);
    let t = Instant::now();
    r.feed(&wire);
    let mut n = 0;
    while let Some(p) = r.try_next().unwrap() {
        assert_eq!(p.body.len(), chunk.len());
        n += 1;
    }
    let dt = t.elapsed().as_secs_f64();
    assert_eq!(n, rounds);
    println!(
        "frame decode (aes+zlib): {:7.1} MiB/s decompressed, {:.3} ms per {} KiB chunk packet (wire {:.0}%)",
        mb / dt,
        dt * 1000.0 / rounds as f64,
        chunk.len() / 1024,
        100.0 * wire.len() as f64 / (chunk.len() * rounds) as f64
    );
}
