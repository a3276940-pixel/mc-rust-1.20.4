//! A running connection: one network thread that reads and dispatches packets, answers
//! keep-alives/pings/teleports itself, and reports game-relevant events over a channel.
//! Any thread may send packets through the shared writer.

use crate::auth::Account;
use crate::conn::{self, ClientError, Conn};
use mc_platform::{Level, Platform};
use mc_protocol::nbt::Nbt;
use mc_protocol::packets::{config, play, ClientInformation, Packet, PluginMessage};
use mc_protocol::{text, FrameWriter, RawPacket};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct SessionConfig {
    pub host: String,
    pub port: u16,
    pub account: Account,
    pub client_info: ClientInformation,
    pub brand: String,
    /// Reported in Chunk Batch Received; the server clamps it to [0.01, 64].
    pub chunks_per_tick: f32,
    pub connect_timeout: Duration,
    /// Disconnect if the server sends nothing for this long (vanilla client: 30 s).
    pub read_timeout: Duration,
}

impl SessionConfig {
    pub fn new(host: &str, port: u16, account: Account) -> Self {
        SessionConfig {
            host: host.to_owned(),
            port,
            account,
            client_info: ClientInformation::default(),
            brand: "mc-rs".into(),
            chunks_per_tick: 32.0,
            connect_timeout: Duration::from_secs(10),
            read_timeout: Duration::from_secs(30),
        }
    }
}

/// Height info for a dimension type, from the registry codec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DimensionInfo {
    pub min_y: i32,
    pub height: i32,
}

#[derive(Debug, Clone)]
pub enum Event {
    LoggedIn { uuid: u128, username: String, compression: Option<i32>, encrypted: bool },
    /// Registry codec received during configuration.
    Registries { dimensions: HashMap<String, DimensionInfo> },
    Joined { entity_id: i32, dimension: String, dimension_type: String, game_mode: u8, view_distance: i32 },
    Respawned { dimension: String },
    /// Position after a server teleport (already confirmed).
    Teleported { pos: [f64; 3], rot: [f32; 2] },
    /// Full Chunk Data and Update Light body (including the x/z header), for the world module.
    ChunkLoaded { x: i32, z: i32, body: Vec<u8> },
    ChunkUnloaded { x: i32, z: i32 },
    Chat { text: String, overlay: bool },
    Health { health: f32, food: i32 },
    Disconnected { reason: String },
}

#[derive(Debug, Default, Clone)]
pub struct Stats {
    pub packets_in: u64,
    pub packets_out: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub keep_alives: u64,
    pub chunks: u64,
    pub decode_errors: u64,
    /// (state, id) -> count for packets we don't decode.
    pub unknown: HashMap<(&'static str, i32), u64>,
}

struct Outbound {
    stream: TcpStream,
    writer: FrameWriter,
}

struct Shared {
    out: Mutex<Option<Outbound>>,
    stats: Mutex<Stats>,
    stop: AtomicBool,
}

impl Shared {
    fn send<P: Packet>(&self, p: &P) -> io::Result<()> {
        let mut guard = self.out.lock().unwrap();
        let out = guard.as_mut().ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "not connected"))?;
        let bytes = out.writer.encode(P::ID, &p.to_body());
        out.stream.write_all(&bytes)?;
        let mut s = self.stats.lock().unwrap();
        s.packets_out += 1;
        s.bytes_out += bytes.len() as u64;
        Ok(())
    }
}

pub struct Session {
    events: Receiver<Event>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Session {
    /// Start connecting on a background thread. Progress and errors arrive as events.
    pub fn start(cfg: SessionConfig, platform: Arc<dyn Platform>) -> Session {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(Shared { out: Mutex::new(None), stats: Mutex::default(), stop: AtomicBool::new(false) });
        let sh = shared.clone();
        let thread = std::thread::Builder::new()
            .name("mc-net".into())
            .spawn(move || {
                let reason = match run(&cfg, &*platform, &sh, &tx) {
                    Ok(reason) => reason,
                    Err(e) => e.to_string(),
                };
                platform.log(Level::Info, &format!("session ended: {reason}"));
                if let Some(out) = sh.out.lock().unwrap().take() {
                    let _ = out.stream.shutdown(Shutdown::Both);
                }
                let _ = tx.send(Event::Disconnected { reason });
            })
            .expect("spawn network thread");
        Session { events: rx, shared, thread: Some(thread) }
    }

    pub fn try_event(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    pub fn wait_event(&self, timeout: Duration) -> Option<Event> {
        self.events.recv_timeout(timeout).ok()
    }

    pub fn send<P: Packet>(&self, p: &P) -> io::Result<()> {
        self.shared.send(p)
    }

    /// Respawn after death.
    pub fn respawn(&self) -> io::Result<()> {
        self.send(&play::ClientCommand(0))
    }

    pub fn stats(&self) -> Stats {
        self.shared.stats.lock().unwrap().clone()
    }

    /// Close the connection and join the network thread.
    pub fn stop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(out) = self.shared.out.lock().unwrap().as_ref() {
            let _ = out.stream.shutdown(Shutdown::Both);
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Configuration,
    Play,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            State::Configuration => "configuration",
            State::Play => "play",
        }
    }
}

struct Ctx<'a> {
    cfg: &'a SessionConfig,
    platform: &'a dyn Platform,
    shared: &'a Shared,
    tx: &'a Sender<Event>,
    state: State,
    pos: [f64; 3],
    rot: [f32; 2],
    /// True once the first teleport arrived; before that we must not send movement.
    positioned: bool,
    ticks: u64,
    dimensions: HashMap<String, DimensionInfo>,
}

impl Ctx<'_> {
    fn log(&self, level: Level, msg: &str) {
        self.platform.log(level, msg);
    }

    fn emit(&self, e: Event) {
        let _ = self.tx.send(e);
    }

    fn send<P: Packet>(&self, p: &P) -> Result<(), ClientError> {
        Ok(self.shared.send(p)?)
    }
}

/// Returns the disconnect reason.
fn run(cfg: &SessionConfig, platform: &dyn Platform, shared: &Shared, tx: &Sender<Event>) -> Result<String, ClientError> {
    platform.log(Level::Info, &format!("connecting to {}:{} as {:?}", cfg.host, cfg.port, cfg.account));
    let mut c = Conn::connect(&cfg.host, cfg.port, cfg.connect_timeout)?;
    c.stream.set_read_timeout(Some(cfg.read_timeout))?;
    let lr = conn::login(&mut c, &cfg.host, cfg.port, &cfg.account, platform)?;
    platform.log(
        Level::Info,
        &format!(
            "logged in as {} ({}), compression={:?}, encrypted={}",
            lr.username,
            mc_protocol::codec::uuid_to_string(lr.uuid),
            lr.compression,
            lr.encrypted
        ),
    );
    let _ = tx.send(Event::LoggedIn {
        uuid: lr.uuid,
        username: lr.username.clone(),
        compression: lr.compression,
        encrypted: lr.encrypted,
    });

    // Split: the writer half goes behind a mutex so other threads can send.
    let Conn { stream, mut reader, writer } = c;
    let write_stream = stream.try_clone()?;
    {
        let mut s = shared.stats.lock().unwrap();
        s.bytes_in = reader.bytes_in;
        s.bytes_out = writer.bytes_out;
    }
    *shared.out.lock().unwrap() = Some(Outbound { stream: write_stream, writer });
    if shared.stop.load(Ordering::SeqCst) {
        return Ok("stopped".into());
    }

    let mut ctx = Ctx {
        cfg,
        platform,
        shared,
        tx,
        state: State::Configuration,
        pos: [0.0; 3],
        rot: [0.0; 2],
        positioned: false,
        ticks: 0,
        dimensions: HashMap::new(),
    };
    enter_configuration(&ctx)?;

    let mut stream = stream;
    stream.set_read_timeout(Some(Duration::from_millis(50)))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut last_rx = Instant::now();
    let mut next_tick = Instant::now() + Duration::from_millis(50);
    loop {
        if shared.stop.load(Ordering::SeqCst) {
            return Ok("disconnected by client".into());
        }
        match reader.try_next()? {
            Some(p) => {
                last_rx = Instant::now();
                {
                    let mut s = shared.stats.lock().unwrap();
                    s.packets_in += 1;
                    s.bytes_in = reader.bytes_in;
                }
                if let Some(reason) = handle(&mut ctx, p)? {
                    return Ok(reason);
                }
            }
            None => match stream.read(&mut buf) {
                Ok(0) if shared.stop.load(Ordering::SeqCst) => return Ok("disconnected by client".into()),
                Ok(0) => return Ok("connection closed by server".into()),
                Ok(n) => reader.feed(&buf[..n]),
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
                Err(e) if shared.stop.load(Ordering::SeqCst) => {
                    let _ = e;
                    return Ok("disconnected by client".into());
                }
                Err(e) => return Err(e.into()),
            },
        }
        let now = Instant::now();
        if now >= next_tick {
            next_tick += Duration::from_millis(50);
            if next_tick < now {
                next_tick = now + Duration::from_millis(50);
            }
            tick(&mut ctx)?;
        }
        if now.duration_since(last_rx) > cfg.read_timeout {
            return Ok(format!("timed out (no data for {:?})", cfg.read_timeout));
        }
    }
}

/// Runs 20 times per second.
fn tick(ctx: &mut Ctx) -> Result<(), ClientError> {
    ctx.ticks += 1;
    // Vanilla sends a position at least once every 20 ticks even when idle.
    if ctx.state == State::Play && ctx.positioned && ctx.ticks % 20 == 0 {
        ctx.send(&play::SetPlayerPosition { x: ctx.pos[0], y: ctx.pos[1], z: ctx.pos[2], on_ground: true })?;
    }
    Ok(())
}

fn enter_configuration(ctx: &Ctx) -> Result<(), ClientError> {
    ctx.send(&config::SClientInformation(ctx.cfg.client_info.clone()))?;
    ctx.send(&config::SPluginMessage(PluginMessage::brand(&ctx.cfg.brand)))?;
    Ok(())
}

fn note_unknown(ctx: &Ctx, id: i32, len: usize) {
    let key = (ctx.state.name(), id);
    let first = {
        let mut s = ctx.shared.stats.lock().unwrap();
        let n = s.unknown.entry(key).or_insert(0);
        *n += 1;
        *n == 1
    };
    if first {
        let name = if ctx.state == State::Play { play::Clientbound::name_of(id) } else { "?" };
        ctx.log(Level::Debug, &format!("unhandled {} packet 0x{id:02X} {name} ({len} bytes)", ctx.state.name()));
    }
}

fn reason_text(r: &Option<Nbt>) -> String {
    r.as_ref().map(text::nbt_to_plain).unwrap_or_default()
}

/// Returns Some(reason) when the session should end.
fn handle(ctx: &mut Ctx, p: RawPacket) -> Result<Option<String>, ClientError> {
    match ctx.state {
        State::Configuration => handle_config(ctx, p),
        State::Play => handle_play(ctx, p),
    }
}

fn decode_or_log<T>(ctx: &Ctx, id: i32, r: mc_protocol::codec::Result<T>) -> Option<T> {
    match r {
        Ok(v) => Some(v),
        Err(e) => {
            ctx.shared.stats.lock().unwrap().decode_errors += 1;
            ctx.log(Level::Warn, &format!("failed to decode {} packet 0x{id:02X}: {e}", ctx.state.name()));
            None
        }
    }
}

fn handle_config(ctx: &mut Ctx, p: RawPacket) -> Result<Option<String>, ClientError> {
    use config::Clientbound as C;
    let Some(pkt) = decode_or_log(ctx, p.id, C::decode(p.id, &p.body)) else { return Ok(None) };
    match pkt {
        C::Disconnect(d) => return Ok(Some(reason_text(&d.reason))),
        C::KeepAlive(config::CKeepAlive(id)) => {
            ctx.shared.stats.lock().unwrap().keep_alives += 1;
            ctx.send(&config::SKeepAlive(id))?;
        }
        C::Ping(config::Ping(id)) => ctx.send(&config::Pong(id))?,
        C::RegistryData(r) => {
            ctx.dimensions = r.codec.as_ref().map(dimension_types).unwrap_or_default();
            ctx.log(Level::Debug, &format!("registry codec: {} dimension types", ctx.dimensions.len()));
            ctx.emit(Event::Registries { dimensions: ctx.dimensions.clone() });
        }
        C::AddResourcePack(config::CAddResourcePack(pack)) => {
            for result in resource_pack_answers(ctx, &pack) {
                ctx.send(&config::SResourcePackResponse(config::ResourcePackResponse { uuid: pack.uuid, result }))?;
            }
        }
        C::FinishConfiguration(_) => {
            ctx.send(&config::FinishConfigurationAck)?;
            ctx.state = State::Play;
            ctx.log(Level::Debug, "configuration finished, entering play");
        }
        C::PluginMessage(m) => ctx.log(Level::Trace, &format!("config plugin message on {}", m.0.channel)),
        C::FeatureFlags(f) => ctx.log(Level::Debug, &format!("feature flags: {}", f.flags.join(", "))),
        C::UpdateTags(_) | C::RemoveResourcePack(_) => {}
        C::Unknown { id, len } => note_unknown(ctx, id, len),
    }
    Ok(None)
}

/// Resource packs are not applied yet. Optional packs are declined; for forced packs we report
/// success so the server doesn't kick us, and log that it wasn't applied.
fn resource_pack_answers(ctx: &Ctx, pack: &config::AddResourcePack) -> Vec<i32> {
    if pack.forced {
        ctx.log(Level::Warn, &format!("server requires resource pack {} (not applied, reporting success)", pack.url));
        vec![3, 4, config::PACK_SUCCESS] // accepted, downloaded, successfully loaded
    } else {
        ctx.log(Level::Info, &format!("declining optional resource pack {}", pack.url));
        vec![config::PACK_DECLINED]
    }
}

fn handle_play(ctx: &mut Ctx, p: RawPacket) -> Result<Option<String>, ClientError> {
    use play::Clientbound as C;
    // Chunks are the bulk of traffic; pass the body through without copying it again.
    if p.id == play::ChunkData::ID {
        if p.body.len() < 8 {
            ctx.log(Level::Warn, "short chunk packet");
            return Ok(None);
        }
        let x = i32::from_be_bytes(p.body[0..4].try_into().unwrap());
        let z = i32::from_be_bytes(p.body[4..8].try_into().unwrap());
        ctx.shared.stats.lock().unwrap().chunks += 1;
        ctx.emit(Event::ChunkLoaded { x, z, body: p.body });
        return Ok(None);
    }
    let Some(pkt) = decode_or_log(ctx, p.id, C::decode(p.id, &p.body)) else { return Ok(None) };
    match pkt {
        C::Disconnect(d) => return Ok(Some(reason_text(&d.reason))),
        C::KeepAlive(play::CKeepAlive(id)) => {
            ctx.shared.stats.lock().unwrap().keep_alives += 1;
            ctx.send(&play::SKeepAlive(id))?;
        }
        C::Ping(play::Ping(id)) => ctx.send(&play::Pong(id))?,
        C::Login(l) => {
            ctx.log(
                Level::Info,
                &format!(
                    "joined: entity {} in {} (type {}), game mode {}, view distance {}",
                    l.entity_id, l.spawn.dimension_name, l.spawn.dimension_type, l.spawn.game_mode, l.view_distance
                ),
            );
            // Vanilla re-sends client information after Login; harmless and keeps view distance in sync.
            ctx.send(&play::SClientInformation(ctx.cfg.client_info.clone()))?;
            ctx.emit(Event::Joined {
                entity_id: l.entity_id,
                dimension: l.spawn.dimension_name,
                dimension_type: l.spawn.dimension_type,
                game_mode: l.spawn.game_mode,
                view_distance: l.view_distance,
            });
        }
        C::SyncPosition(t) => {
            let (pos, rot) = t.apply(ctx.pos, ctx.rot);
            ctx.pos = pos;
            ctx.rot = rot;
            ctx.positioned = true;
            ctx.send(&play::ConfirmTeleport(t.teleport_id))?;
            ctx.send(&play::SetPlayerPositionRotation {
                x: pos[0],
                y: pos[1],
                z: pos[2],
                yaw: rot[0],
                pitch: rot[1],
                on_ground: false,
            })?;
            ctx.log(Level::Debug, &format!("teleported to {:.2} {:.2} {:.2}", pos[0], pos[1], pos[2]));
            ctx.emit(Event::Teleported { pos, rot });
        }
        C::ChunkBatchStart(_) => {}
        C::ChunkBatchFinished(play::ChunkBatchFinished(n)) => {
            ctx.log(Level::Trace, &format!("chunk batch of {n}"));
            ctx.send(&play::ChunkBatchReceived(ctx.cfg.chunks_per_tick))?;
        }
        C::UnloadChunk(u) => ctx.emit(Event::ChunkUnloaded { x: u.x, z: u.z }),
        C::SystemChat(m) => {
            let text = reason_text(&m.content);
            if !m.overlay {
                ctx.log(Level::Info, &format!("[chat] {text}"));
            }
            ctx.emit(Event::Chat { text, overlay: m.overlay });
        }
        C::SetHealth(h) => ctx.emit(Event::Health { health: h.health, food: h.food }),
        C::Respawn(r) => {
            ctx.log(Level::Info, &format!("respawned in {}", r.spawn.dimension_name));
            ctx.emit(Event::Respawned { dimension: r.spawn.dimension_name });
        }
        C::StartConfiguration(_) => {
            ctx.send(&play::AcknowledgeConfiguration)?;
            ctx.state = State::Configuration;
            ctx.positioned = false;
            ctx.log(Level::Info, "server requested reconfiguration");
            enter_configuration(ctx)?;
        }
        C::AddResourcePack(play::CAddResourcePack(pack)) => {
            for result in resource_pack_answers(ctx, &pack) {
                ctx.send(&play::SResourcePackResponse(config::ResourcePackResponse { uuid: pack.uuid, result }))?;
            }
        }
        C::GameEvent(_)
        | C::BundleDelimiter(_)
        | C::PluginMessage(_)
        | C::RemoveResourcePack(_)
        | C::SetCenterChunk(_)
        | C::SetDefaultSpawn(_)
        | C::UpdateTime(_) => {}
        C::ChunkData(_) => unreachable!("handled above"),
        C::Unknown { id, len } => note_unknown(ctx, id, len),
    }
    Ok(None)
}

/// Extract min_y/height of every dimension type from the 1.20.4 registry codec.
pub fn dimension_types(codec: &Nbt) -> HashMap<String, DimensionInfo> {
    let mut out = HashMap::new();
    let entries = codec.get("minecraft:dimension_type").and_then(|r| r.get("value")).and_then(Nbt::as_list);
    for e in entries.unwrap_or_default() {
        let name = e.get("name").and_then(Nbt::as_str);
        let el = e.get("element");
        let min_y = el.and_then(|el| el.get("min_y")).and_then(Nbt::as_i64);
        let height = el.and_then(|el| el.get("height")).and_then(Nbt::as_i64);
        if let (Some(name), Some(min_y), Some(height)) = (name, min_y, height) {
            out.insert(name.to_owned(), DimensionInfo { min_y: min_y as i32, height: height as i32 });
        }
    }
    out
}
