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
    /// Resolves translation keys in chat and kick messages (the client's language file).
    pub translator: Option<Translator>,
    /// The app simulates the player: the session then neither confirms teleports nor sends
    /// positions itself, and passes Synchronize Player Position on as [`Event::SyncPosition`].
    pub app_moves_player: bool,
}

/// Translation callback: key + flattened arguments -> text.
#[derive(Clone)]
pub struct Translator(pub Arc<TranslateFn>);

pub type TranslateFn = dyn Fn(&str, &[String]) -> String + Send + Sync;

impl std::fmt::Debug for Translator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Translator")
    }
}

impl Translator {
    pub fn as_fn(&self) -> &dyn Fn(&str, &[String]) -> String {
        &*self.0
    }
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
            translator: None,
            app_moves_player: false,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    LoggedIn {
        uuid: u128,
        username: String,
        compression: Option<i32>,
        encrypted: bool,
    },
    /// Registry codec received during configuration (dimension heights, biomes; see mc-world).
    Registries {
        codec: Arc<Nbt>,
    },
    Joined {
        entity_id: i32,
        dimension: String,
        dimension_type: String,
        game_mode: u8,
        view_distance: i32,
        hashed_seed: i64,
    },
    Respawned {
        dimension: String,
        dimension_type: String,
        game_mode: u8,
        hashed_seed: i64,
    },
    /// Position after a server teleport (already confirmed). Not sent with `app_moves_player`.
    Teleported {
        pos: [f64; 3],
        rot: [f32; 2],
    },
    /// Synchronize Player Position for the app to apply and confirm (`app_moves_player`).
    SyncPosition(play::SyncPosition),
    GameMode(u8),
    /// Set Time: (world age, day time; a negative day time stops the daylight cycle).
    Time {
        game_time: i64,
        day_time: i64,
    },
    /// Weather game events (1 begin rain, 2 end rain, 7 rain level, 8 thunder level).
    Weather {
        event: u8,
        value: f32,
    },
    Abilities(play::CPlayerAbilities),
    /// Attributes of the player's own entity.
    Attributes(Vec<play::AttributeSnapshot>),
    /// Velocity set by the server for the player's own entity, in blocks per tick.
    Velocity([f64; 3]),
    /// All slots of a window (0 = the player's inventory).
    Container(play::SetContainerContent),
    ContainerSlot(play::SetContainerSlot),
    /// The selected hotbar slot, 0..8.
    HeldSlot(i8),
    EntitySpawned(play::SpawnEntity),
    EntitiesRemoved(Vec<i32>),
    EntityMoved(play::MoveEntity),
    EntityTeleported(play::TeleportEntity),
    EntityHeadTurned(play::RotateHead),
    ExperienceOrbSpawned(play::SpawnExperienceOrb),
    /// Another entity's velocity, in blocks per tick.
    EntityVelocity {
        id: i32,
        velocity: [f64; 3],
    },
    /// Changed entity data values (dropped items' stacks and the like).
    EntityMetadata(play::SetEntityMetadata),
    /// A block entity's NBT from the server (sign text, banner patterns, skull owner).
    BlockEntityData(play::BlockEntityData),
    /// A block event: chest lids, shulker boxes and bells animate on these.
    BlockAction(play::BlockAction),
    /// Full Chunk Data and Update Light body (including the x/z header), for the world module.
    ChunkLoaded {
        x: i32,
        z: i32,
        body: Vec<u8>,
    },
    ChunkUnloaded {
        x: i32,
        z: i32,
    },
    /// Raw bodies of world-update packets; their layouts are owned by mc-world.
    BlockUpdate {
        body: Vec<u8>,
    },
    SectionUpdate {
        body: Vec<u8>,
    },
    LightUpdate {
        body: Vec<u8>,
    },
    CenterChunk {
        x: i32,
        z: i32,
    },
    Chat {
        text: String,
        overlay: bool,
    },
    /// Player or disguised chat; format with the chat type's translation key (see mc-world
    /// `RegistryInfo::chat_types`), e.g. `chat.type.text` = "<%s> %s".
    PlayerChat {
        chat_type: i32,
        sender: String,
        content: String,
        target: Option<String>,
    },
    Health {
        health: f32,
        food: i32,
    },
    Disconnected {
        reason: String,
    },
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
        let out = guard
            .as_mut()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "not connected"))?;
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
        let shared = Arc::new(Shared {
            out: Mutex::new(None),
            stats: Mutex::default(),
            stop: AtomicBool::new(false),
        });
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
        Session {
            events: rx,
            shared,
            thread: Some(thread),
        }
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
    /// The player's entity id (from Login).
    entity_id: i32,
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
fn run(
    cfg: &SessionConfig,
    platform: &dyn Platform,
    shared: &Shared,
    tx: &Sender<Event>,
) -> Result<String, ClientError> {
    platform.log(
        Level::Info,
        &format!(
            "connecting to {}:{} as {:?}",
            cfg.host, cfg.port, cfg.account
        ),
    );
    let mut c = Conn::connect(&cfg.host, cfg.port, cfg.connect_timeout)?;
    c.stream.set_read_timeout(Some(cfg.read_timeout))?;
    let lr = conn::login(
        &mut c,
        &cfg.host,
        cfg.port,
        &cfg.account,
        platform,
        cfg.translator.as_ref(),
    )?;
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
    let Conn {
        stream,
        mut reader,
        writer,
    } = c;
    let write_stream = stream.try_clone()?;
    {
        let mut s = shared.stats.lock().unwrap();
        s.bytes_in = reader.bytes_in;
        s.bytes_out = writer.bytes_out;
    }
    *shared.out.lock().unwrap() = Some(Outbound {
        stream: write_stream,
        writer,
    });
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
        entity_id: 0,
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
                Ok(0) if shared.stop.load(Ordering::SeqCst) => {
                    return Ok("disconnected by client".into())
                }
                Ok(0) => return Ok("connection closed by server".into()),
                Ok(n) => reader.feed(&buf[..n]),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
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
    if ctx.state == State::Play
        && ctx.positioned
        && !ctx.cfg.app_moves_player
        && ctx.ticks % 20 == 0
    {
        ctx.send(&play::SetPlayerPosition {
            x: ctx.pos[0],
            y: ctx.pos[1],
            z: ctx.pos[2],
            on_ground: true,
        })?;
    }
    Ok(())
}

fn enter_configuration(ctx: &Ctx) -> Result<(), ClientError> {
    ctx.send(&config::SClientInformation(ctx.cfg.client_info.clone()))?;
    ctx.send(&config::SPluginMessage(PluginMessage::brand(
        &ctx.cfg.brand,
    )))?;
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
        let name = if ctx.state == State::Play {
            play::Clientbound::name_of(id)
        } else {
            "?"
        };
        ctx.log(
            Level::Debug,
            &format!(
                "unhandled {} packet 0x{id:02X} {name} ({len} bytes)",
                ctx.state.name()
            ),
        );
    }
}

fn reason_text(ctx: &Ctx, r: &Option<Nbt>) -> String {
    let tr = ctx.cfg.translator.as_ref().map(Translator::as_fn);
    r.as_ref()
        .map(|n| text::nbt_to_plain_with(n, tr))
        .unwrap_or_default()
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
            ctx.log(
                Level::Warn,
                &format!(
                    "failed to decode {} packet 0x{id:02X}: {e}",
                    ctx.state.name()
                ),
            );
            None
        }
    }
}

fn handle_config(ctx: &mut Ctx, p: RawPacket) -> Result<Option<String>, ClientError> {
    use config::Clientbound as C;
    let Some(pkt) = decode_or_log(ctx, p.id, C::decode(p.id, &p.body)) else {
        return Ok(None);
    };
    match pkt {
        C::Disconnect(d) => return Ok(Some(reason_text(ctx, &d.reason))),
        C::KeepAlive(config::CKeepAlive(id)) => {
            ctx.shared.stats.lock().unwrap().keep_alives += 1;
            ctx.send(&config::SKeepAlive(id))?;
        }
        C::Ping(config::Ping(id)) => ctx.send(&config::Pong(id))?,
        C::RegistryData(r) => {
            let codec = r.codec.unwrap_or(Nbt::Compound(Vec::new()));
            let registries = codec.as_compound().map_or(0, |c| c.len());
            ctx.log(
                Level::Debug,
                &format!("registry codec: {registries} registries"),
            );
            ctx.emit(Event::Registries {
                codec: Arc::new(codec),
            });
        }
        C::AddResourcePack(config::CAddResourcePack(pack)) => {
            for result in resource_pack_answers(ctx, &pack) {
                ctx.send(&config::SResourcePackResponse(
                    config::ResourcePackResponse {
                        uuid: pack.uuid,
                        result,
                    },
                ))?;
            }
        }
        C::FinishConfiguration(_) => {
            ctx.send(&config::FinishConfigurationAck)?;
            ctx.state = State::Play;
            ctx.log(Level::Debug, "configuration finished, entering play");
        }
        C::PluginMessage(m) => ctx.log(
            Level::Trace,
            &format!("config plugin message on {}", m.0.channel),
        ),
        C::FeatureFlags(f) => ctx.log(
            Level::Debug,
            &format!("feature flags: {}", f.flags.join(", ")),
        ),
        C::UpdateTags(_) | C::RemoveResourcePack(_) => {}
        C::Unknown { id, len } => note_unknown(ctx, id, len),
    }
    Ok(None)
}

/// Resource packs are not applied yet. Optional packs are declined; for forced packs we report
/// success so the server doesn't kick us, and log that it wasn't applied.
fn resource_pack_answers(ctx: &Ctx, pack: &config::AddResourcePack) -> Vec<i32> {
    if pack.forced {
        ctx.log(
            Level::Warn,
            &format!(
                "server requires resource pack {} (not applied, reporting success)",
                pack.url
            ),
        );
        vec![3, 4, config::PACK_SUCCESS] // accepted, downloaded, successfully loaded
    } else {
        ctx.log(
            Level::Info,
            &format!("declining optional resource pack {}", pack.url),
        );
        vec![config::PACK_DECLINED]
    }
}

fn handle_play(ctx: &mut Ctx, p: RawPacket) -> Result<Option<String>, ClientError> {
    use play::Clientbound as C;
    // World-update packets go to mc-world undecoded.
    match p.id {
        play::BLOCK_UPDATE_ID => {
            ctx.emit(Event::BlockUpdate { body: p.body });
            return Ok(None);
        }
        play::UPDATE_SECTION_BLOCKS_ID => {
            ctx.emit(Event::SectionUpdate { body: p.body });
            return Ok(None);
        }
        play::UPDATE_LIGHT_ID => {
            ctx.emit(Event::LightUpdate { body: p.body });
            return Ok(None);
        }
        _ => {}
    }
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
    let Some(pkt) = decode_or_log(ctx, p.id, C::decode(p.id, &p.body)) else {
        return Ok(None);
    };
    match pkt {
        C::Disconnect(d) => return Ok(Some(reason_text(ctx, &d.reason))),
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
                    l.entity_id,
                    l.spawn.dimension_name,
                    l.spawn.dimension_type,
                    l.spawn.game_mode,
                    l.view_distance
                ),
            );
            // Vanilla re-sends client information after Login; harmless and keeps view distance in sync.
            ctx.entity_id = l.entity_id;
            ctx.send(&play::SClientInformation(ctx.cfg.client_info.clone()))?;
            ctx.emit(Event::Joined {
                entity_id: l.entity_id,
                dimension: l.spawn.dimension_name,
                dimension_type: l.spawn.dimension_type,
                game_mode: l.spawn.game_mode,
                view_distance: l.view_distance,
                hashed_seed: l.spawn.hashed_seed,
            });
        }
        C::SyncPosition(t) if ctx.cfg.app_moves_player => {
            ctx.positioned = true;
            ctx.emit(Event::SyncPosition(t));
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
            ctx.log(
                Level::Debug,
                &format!("teleported to {:.2} {:.2} {:.2}", pos[0], pos[1], pos[2]),
            );
            ctx.emit(Event::Teleported { pos, rot });
        }
        C::ChunkBatchStart(_) => {}
        C::ChunkBatchFinished(play::ChunkBatchFinished(n)) => {
            ctx.log(Level::Trace, &format!("chunk batch of {n}"));
            ctx.send(&play::ChunkBatchReceived(ctx.cfg.chunks_per_tick))?;
        }
        C::UnloadChunk(u) => ctx.emit(Event::ChunkUnloaded { x: u.x, z: u.z }),
        C::SystemChat(m) => {
            let text = reason_text(ctx, &m.content);
            if !m.overlay {
                ctx.log(Level::Info, &format!("[chat] {text}"));
            }
            ctx.emit(Event::Chat {
                text,
                overlay: m.overlay,
            });
        }
        C::SetHealth(h) => ctx.emit(Event::Health {
            health: h.health,
            food: h.food,
        }),
        C::PlayerChat(m) => {
            // Filtered messages are hidden entirely (filter 1), as vanilla does by default.
            if m.filter != 1 {
                let content = match &m.unsigned_content {
                    Some(c) => reason_text(ctx, &Some(c.clone())),
                    None => m.message.clone(),
                };
                let sender = reason_text(ctx, &m.sender_name);
                let target = m
                    .target_name
                    .as_ref()
                    .map(|t| reason_text(ctx, &Some(t.clone())));
                ctx.log(Level::Info, &format!("[chat] <{sender}> {content}"));
                ctx.emit(Event::PlayerChat {
                    chat_type: m.chat_type,
                    sender,
                    content,
                    target,
                });
            }
        }
        C::DisguisedChat(m) => {
            let content = reason_text(ctx, &m.message);
            let sender = reason_text(ctx, &m.sender_name);
            let target = m
                .target_name
                .as_ref()
                .map(|t| reason_text(ctx, &Some(t.clone())));
            ctx.log(Level::Info, &format!("[chat] [{sender}] {content}"));
            ctx.emit(Event::PlayerChat {
                chat_type: m.chat_type,
                sender,
                content,
                target,
            });
        }
        C::Respawn(r) => {
            ctx.log(
                Level::Info,
                &format!("respawned in {}", r.spawn.dimension_name),
            );
            ctx.emit(Event::Respawned {
                dimension: r.spawn.dimension_name,
                dimension_type: r.spawn.dimension_type,
                game_mode: r.spawn.game_mode,
                hashed_seed: r.spawn.hashed_seed,
            });
        }
        C::SetCenterChunk(c) => ctx.emit(Event::CenterChunk { x: c.x, z: c.z }),
        C::StartConfiguration(_) => {
            ctx.send(&play::AcknowledgeConfiguration)?;
            ctx.state = State::Configuration;
            ctx.positioned = false;
            ctx.log(Level::Info, "server requested reconfiguration");
            enter_configuration(ctx)?;
        }
        C::AddResourcePack(play::CAddResourcePack(pack)) => {
            for result in resource_pack_answers(ctx, &pack) {
                ctx.send(&play::SResourcePackResponse(config::ResourcePackResponse {
                    uuid: pack.uuid,
                    result,
                }))?;
            }
        }
        C::GameEvent(e) if e.event == play::GameEvent::CHANGE_GAME_MODE => {
            ctx.emit(Event::GameMode(e.value as u8))
        }
        C::GameEvent(e) if matches!(e.event, 1 | 2 | 7 | 8) => ctx.emit(Event::Weather {
            event: e.event,
            value: e.value,
        }),
        C::UpdateTime(t) => ctx.emit(Event::Time {
            game_time: t.world_age,
            day_time: t.time_of_day,
        }),
        C::PlayerAbilities(a) => ctx.emit(Event::Abilities(a)),
        C::UpdateAttributes(a) if a.entity_id == ctx.entity_id => {
            ctx.emit(Event::Attributes(a.attributes))
        }
        C::SetEntityMotion(m) if m.entity_id != ctx.entity_id => ctx.emit(Event::EntityVelocity {
            id: m.entity_id,
            velocity: m.velocity.map(|v| v as f64 / 8000.0),
        }),
        C::SetEntityMotion(m) => {
            ctx.emit(Event::Velocity(m.velocity.map(|v| v as f64 / 8000.0)));
        }
        C::SetContainerContent(c) => ctx.emit(Event::Container(c)),
        C::SetContainerSlot(s) => ctx.emit(Event::ContainerSlot(s)),
        C::SetHeldItem(play::CSetHeldItem(slot)) => ctx.emit(Event::HeldSlot(slot)),
        C::SpawnEntity(s) => ctx.emit(Event::EntitySpawned(s)),
        C::RemoveEntities(play::RemoveEntities(ids)) => ctx.emit(Event::EntitiesRemoved(ids)),
        C::MoveEntityPos(play::MoveEntityPos(m))
        | C::MoveEntityPosRot(play::MoveEntityPosRot(m))
        | C::MoveEntityRot(play::MoveEntityRot(m)) => ctx.emit(Event::EntityMoved(m)),
        C::TeleportEntity(t) => ctx.emit(Event::EntityTeleported(t)),
        C::RotateHead(h) => ctx.emit(Event::EntityHeadTurned(h)),
        C::SpawnExperienceOrb(o) => ctx.emit(Event::ExperienceOrbSpawned(o)),
        C::SetEntityMetadata(m) => ctx.emit(Event::EntityMetadata(m)),
        C::BlockEntityData(d) => ctx.emit(Event::BlockEntityData(d)),
        C::BlockAction(a) => ctx.emit(Event::BlockAction(a)),
        C::GameEvent(_)
        | C::UpdateAttributes(_)
        | C::BlockChangedAck(_)
        | C::BundleDelimiter(_)
        | C::PluginMessage(_)
        | C::RemoveResourcePack(_)
        | C::SetDefaultSpawn(_) => {}
        C::ChunkData(_) => unreachable!("handled above"),
        C::Unknown { id, len } => note_unknown(ctx, id, len),
    }
    Ok(None)
}
