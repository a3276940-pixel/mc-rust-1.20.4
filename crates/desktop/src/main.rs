//! `mcc` — headless debug client.
//!
//!   mcc status <host[:port]>
//!   mcc join <host[:port]> [--name NAME] [--seconds N] [--dump-chunks DIR] [--max-dump N] [-v|-vv]

use mc_client::{parse_address, query_status, Account, Event, Session, SessionConfig};
use mc_platform::{Level, Platform};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct StderrPlatform {
    max: Level,
    start: Instant,
}

impl Platform for StderrPlatform {
    fn log(&self, level: Level, msg: &str) {
        if level <= self.max {
            eprintln!("[{:8.3}] {level:5} {msg}", self.start.elapsed().as_secs_f64());
        }
    }
}

fn usage() -> ! {
    eprintln!(
        "usage:\n  mcc status <host[:port]>\n  mcc join <host[:port]> [--name NAME] [--seconds N] \
         [--dump-chunks DIR] [--max-dump N] [-v|-vv]"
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
    let mut positional = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-v" => verbosity = 1,
            "-vv" => verbosity = 2,
            "--name" => name = it.next().cloned().unwrap_or_else(|| usage()),
            "--seconds" => seconds = Some(it.next().and_then(|s| s.parse().ok()).unwrap_or_else(|| usage())),
            "--dump-chunks" => dump_dir = Some(it.next().cloned().unwrap_or_else(|| usage())),
            "--max-dump" => max_dump = it.next().and_then(|s| s.parse().ok()).unwrap_or_else(|| usage()),
            s if s.starts_with('-') => usage(),
            _ => positional.push(a.clone()),
        }
    }
    let max = [Level::Info, Level::Debug, Level::Trace][verbosity];
    let platform = Arc::new(StderrPlatform { max, start: Instant::now() });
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
            let code = join(&host, port, &name, seconds, dump_dir, max_dump, platform);
            std::process::exit(code)
        }
        _ => usage(),
    }
}

fn join(
    host: &str,
    port: u16,
    name: &str,
    seconds: Option<u64>,
    dump_dir: Option<String>,
    max_dump: usize,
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
    let mut loaded = std::collections::HashSet::new();
    let mut exit = 0;
    if let Some(d) = &dump_dir {
        std::fs::create_dir_all(d).expect("create dump dir");
    }
    loop {
        if deadline.is_some_and(|d| Instant::now() >= d) {
            platform.log(Level::Info, "time limit reached, disconnecting");
            break;
        }
        let Some(ev) = session.wait_event(Duration::from_millis(200)) else { continue };
        match ev {
            Event::Joined { .. } => joined_at = Some(started.elapsed()),
            Event::ChunkLoaded { x, z, body } => {
                first_chunk_at.get_or_insert(started.elapsed());
                chunks_loaded += 1;
                chunk_bytes += body.len() as u64;
                loaded.insert((x, z));
                if let Some(d) = &dump_dir {
                    if dumped < max_dump {
                        let path = format!("{d}/chunk_{x}_{z}.bin");
                        std::fs::write(&path, &body).expect("write chunk dump");
                        platform.log(Level::Info, &format!("dumped {path} ({} bytes)", body.len()));
                        dumped += 1;
                    }
                }
            }
            Event::ChunkUnloaded { x, z } => {
                loaded.remove(&(x, z));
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
    println!("chunks received    {chunks_loaded} ({} still loaded, {:.1} KiB raw)", loaded.len(), chunk_bytes as f64 / 1024.0);
    println!("packets in/out     {}/{}", stats.packets_in, stats.packets_out);
    println!("wire bytes in/out  {:.1} KiB / {:.1} KiB", stats.bytes_in as f64 / 1024.0, stats.bytes_out as f64 / 1024.0);
    println!("keep-alives        {}", stats.keep_alives);
    println!("decode errors      {}", stats.decode_errors);
    let mut unknown: Vec<_> = stats.unknown.iter().collect();
    unknown.sort_by_key(|(k, n)| (std::cmp::Reverse(**n), **k));
    let list: Vec<String> = unknown
        .iter()
        .map(|((state, id), n)| {
            let nm = if *state == "play" { mc_protocol::packets::play::Clientbound::name_of(*id) } else { "?" };
            format!("{state}/0x{id:02X} {nm} x{n}")
        })
        .collect();
    println!("unhandled packets  {}", if list.is_empty() { "none".into() } else { list.join(", ") });
    exit
}
