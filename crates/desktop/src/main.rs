//! `mcc` — headless debug client.
//!
//!   mcc status <host[:port]>
//!   mcc join <host[:port]> [--name NAME] [--seconds N] [--dump-chunks DIR] [--max-dump N]
//!            [--watch x,y,z]... [-v|-vv]

use mc_client::{parse_address, query_status, Account, Event, Session, SessionConfig};
use mc_platform::{Level, Platform};
use mc_world::{BlockState, RegistryInfo, World, WorldShape};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct StderrPlatform {
    max: Level,
    start: Instant,
}

impl Platform for StderrPlatform {
    fn log(&self, level: Level, msg: &str) {
        if level <= self.max {
            eprintln!(
                "[{:8.3}] {level:5} {msg}",
                self.start.elapsed().as_secs_f64()
            );
        }
    }
}

fn usage() -> ! {
    eprintln!(
        "usage:\n  mcc status <host[:port]>\n  mcc join <host[:port]> [--name NAME] [--seconds N] \
         [--dump-chunks DIR] [--max-dump N] [--watch x,y,z]... [-v|-vv]"
    );
    std::process::exit(2)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut verbosity = 0;
    let mut name = "RustClient".to_string();
    let mut seconds: Option<u64> = None;
    let mut dump_dir: Option<String> = None;
    let mut max_dump = 4usize;
    let mut watch = Vec::new();
    let mut positional = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-v" => verbosity = 1,
            "-vv" => verbosity = 2,
            "--name" => name = it.next().cloned().unwrap_or_else(|| usage()),
            "--seconds" => {
                seconds = Some(
                    it.next()
                        .and_then(|s| s.parse().ok())
                        .unwrap_or_else(|| usage()),
                )
            }
            "--dump-chunks" => dump_dir = Some(it.next().cloned().unwrap_or_else(|| usage())),
            "--max-dump" => {
                max_dump = it
                    .next()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or_else(|| usage())
            }
            "--watch" => watch.push(
                it.next()
                    .and_then(|s| parse_xyz(s))
                    .unwrap_or_else(|| usage()),
            ),
            s if s.starts_with('-') => usage(),
            _ => positional.push(a.clone()),
        }
    }
    let max = [Level::Info, Level::Debug, Level::Trace][verbosity];
    let platform = Arc::new(StderrPlatform {
        max,
        start: Instant::now(),
    });
    let (cmd, addr) = match positional.as_slice() {
        [c, a] => (c.as_str(), a.as_str()),
        _ => usage(),
    };
    let (host, port) = parse_address(addr).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2)
    });

    match cmd {
        "status" => match query_status(&host, port, Duration::from_secs(5)) {
            Ok(s) => {
                println!("version:  {} (protocol {})", s.version_name, s.protocol);
                println!("players:  {}/{}", s.online, s.max);
                println!("motd:     {}", s.motd);
                println!("ping:     {:.1} ms", s.ping.as_secs_f64() * 1000.0);
                if verbosity > 0 {
                    println!("raw:      {}", s.json);
                }
            }
            Err(e) => {
                eprintln!("status failed: {e}");
                std::process::exit(1)
            }
        },
        "join" => {
            if let Err(e) = mc_client::auth::validate_username(&name) {
                eprintln!("{e}");
                std::process::exit(2)
            }
            let code = join(
                &host, port, &name, seconds, dump_dir, max_dump, &watch, platform,
            );
            std::process::exit(code)
        }
        _ => usage(),
    }
}

#[derive(Default)]
struct ParseStats {
    ok: u64,
    errors: u64,
    total: Duration,
    max: Duration,
    block_updates: u64,
}

impl ParseStats {
    fn record(&mut self, d: Duration) {
        self.ok += 1;
        self.total += d;
        self.max = self.max.max(d);
    }
}

#[allow(clippy::too_many_arguments)]
fn join(
    host: &str,
    port: u16,
    name: &str,
    seconds: Option<u64>,
    dump_dir: Option<String>,
    max_dump: usize,
    watch: &[(i32, i32, i32)],
    platform: Arc<StderrPlatform>,
) -> i32 {
    let cfg = SessionConfig::new(host, port, Account::offline(name));
    let started = Instant::now();
    let mut session = Session::start(cfg, platform.clone());
    let deadline = seconds.map(|s| started + Duration::from_secs(s));
    let mut joined_at = None;
    let mut first_chunk_at = None;
    let mut chunks_loaded = 0u64;
    let mut dumped = 0usize;
    let mut chunk_bytes = 0u64;
    let mut exit = 0;
    let mut registry = RegistryInfo::default();
    let mut world = World::new(WorldShape::OVERWORLD, 8);
    let mut parse = ParseStats::default();
    let mut feet: Option<[f64; 3]> = None;
    let mut watched: Vec<(i32, i32, i32, Option<BlockState>)> =
        watch.iter().map(|&(x, y, z)| (x, y, z, None)).collect();
    if let Some(d) = &dump_dir {
        std::fs::create_dir_all(d).expect("create dump dir");
    }
    loop {
        if deadline.is_some_and(|d| Instant::now() >= d) {
            platform.log(Level::Info, "time limit reached, disconnecting");
            break;
        }
        let Some(ev) = session.wait_event(Duration::from_millis(200)) else {
            continue;
        };
        let mut world_changed = false;
        match ev {
            Event::Registries { codec } => registry = RegistryInfo::from_codec(&codec),
            Event::Joined {
                dimension_type,
                view_distance,
                ..
            } => {
                joined_at = Some(started.elapsed());
                let shape = registry
                    .shape(&dimension_type)
                    .unwrap_or(WorldShape::OVERWORLD);
                platform.log(
                    Level::Info,
                    &format!("world shape for {dimension_type}: {shape:?}"),
                );
                world = World::new(shape, view_distance);
            }
            Event::Respawned { dimension_type, .. } => {
                world.reset(
                    registry
                        .shape(&dimension_type)
                        .unwrap_or(WorldShape::OVERWORLD),
                );
            }
            Event::Teleported { pos, .. } => feet = Some(pos),
            Event::CenterChunk { x, z } => world.set_center(x, z),
            Event::ChunkLoaded { x, z, body } => {
                first_chunk_at.get_or_insert(started.elapsed());
                chunks_loaded += 1;
                chunk_bytes += body.len() as u64;
                if let Some(d) = &dump_dir {
                    if dumped < max_dump {
                        let path = format!("{d}/chunk_{x}_{z}.bin");
                        std::fs::write(&path, &body).expect("write chunk dump");
                        platform.log(
                            Level::Info,
                            &format!("dumped {path} ({} bytes)", body.len()),
                        );
                        dumped += 1;
                    }
                }
                let t = Instant::now();
                match world.load_chunk(&body) {
                    Ok(_) => parse.record(t.elapsed()),
                    Err(e) => {
                        parse.errors += 1;
                        platform.log(Level::Warn, &format!("chunk {x},{z} failed to parse: {e}"));
                    }
                }
                world_changed = true;
            }
            Event::ChunkUnloaded { x, z } => world.unload(x, z),
            Event::BlockUpdate { body } => {
                match world.apply_block_update(&body) {
                    Ok(_) => parse.block_updates += 1,
                    Err(e) => platform.log(Level::Warn, &format!("bad block update: {e}")),
                }
                world_changed = true;
            }
            Event::SectionUpdate { body } => {
                match world.apply_section_update(&body) {
                    Ok(n) => parse.block_updates += n as u64,
                    Err(e) => platform.log(Level::Warn, &format!("bad section update: {e}")),
                }
                world_changed = true;
            }
            Event::LightUpdate { body } => {
                if let Err(e) = world.apply_light_update(&body) {
                    platform.log(Level::Warn, &format!("bad light update: {e}"));
                }
            }
            Event::Health { health, .. } if health <= 0.0 => {
                platform.log(Level::Info, "died; respawning");
                let _ = session.respawn();
            }
            Event::Disconnected { reason } => {
                platform.log(Level::Info, &format!("disconnected: {reason}"));
                exit = 1;
                break;
            }
            _ => {}
        }
        if world_changed {
            // Report what the player stands on once its chunk is present.
            if let Some(p) = feet {
                let (x, y, z) = (
                    p[0].floor() as i32,
                    p[1].floor() as i32,
                    p[2].floor() as i32,
                );
                if world.chunk(x >> 4, z >> 4).is_some() {
                    let below = (y - 3..y)
                        .rev()
                        .map(|yy| (yy, world.block(x, yy, z)))
                        .find(|(_, b)| !b.is_air());
                    match below {
                        Some((yy, b)) => platform
                            .log(Level::Info, &format!("standing above {b} at {x} {yy} {z}")),
                        None => platform
                            .log(Level::Info, &format!("no block within 3 below {x} {y} {z}")),
                    }
                    feet = None;
                }
            }
            for (x, y, z, last) in watched.iter_mut() {
                if world.chunk(*x >> 4, *z >> 4).is_none() {
                    continue;
                }
                let now = world.block(*x, *y, *z);
                if *last != Some(now) {
                    platform.log(Level::Info, &format!("watch {x} {y} {z}: {now}"));
                    *last = Some(now);
                }
            }
        }
    }
    let stats = session.stats();
    session.stop();
    let total = started.elapsed();
    println!("--- session summary ---");
    println!("connected for      {:.1} s", total.as_secs_f64());
    if let Some(j) = joined_at {
        println!("time to join       {:.0} ms", j.as_secs_f64() * 1000.0);
    }
    if let Some(c) = first_chunk_at {
        println!("time to 1st chunk  {:.0} ms", c.as_secs_f64() * 1000.0);
    }
    println!(
        "chunks received    {chunks_loaded} ({} in world, {:.1} KiB raw)",
        world.len(),
        chunk_bytes as f64 / 1024.0
    );
    println!(
        "chunk parse        {} ok, {} failed, avg {:.3} ms, max {:.3} ms",
        parse.ok,
        parse.errors,
        parse.total.as_secs_f64() * 1000.0 / parse.ok.max(1) as f64,
        parse.max.as_secs_f64() * 1000.0
    );
    println!(
        "world memory       {:.1} MiB ({} chunks)",
        world.heap_bytes() as f64 / (1024.0 * 1024.0),
        world.len()
    );
    println!("block updates      {}", parse.block_updates);
    println!(
        "packets in/out     {}/{}",
        stats.packets_in, stats.packets_out
    );
    println!(
        "wire bytes in/out  {:.1} KiB / {:.1} KiB",
        stats.bytes_in as f64 / 1024.0,
        stats.bytes_out as f64 / 1024.0
    );
    println!("keep-alives        {}", stats.keep_alives);
    println!("decode errors      {}", stats.decode_errors);
    let mut unknown: Vec<_> = stats.unknown.iter().collect();
    unknown.sort_by_key(|(k, n)| (std::cmp::Reverse(**n), **k));
    let list: Vec<String> = unknown
        .iter()
        .map(|((state, id), n)| {
            let nm = if *state == "play" {
                mc_protocol::packets::play::Clientbound::name_of(*id)
            } else {
                "?"
            };
            format!("{state}/0x{id:02X} {nm} x{n}")
        })
        .collect();
    println!(
        "unhandled packets  {}",
        if list.is_empty() {
            "none".into()
        } else {
            list.join(", ")
        }
    );
    exit
}

fn parse_xyz(s: &str) -> Option<(i32, i32, i32)> {
    let v: Vec<i32> = s
        .split(',')
        .map(|p| p.trim().parse().ok())
        .collect::<Option<_>>()?;
    match v.as_slice() {
        [x, y, z] => Some((*x, *y, *z)),
        _ => None,
    }
}
