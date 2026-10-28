//! The client application shared by the desktop window and the iOS shell: vanilla-style
//! menus drawn from the user's jar, the server list, and the connection flow.
//! Platform front-ends feed `Input`s and call `frame`; they never see screens or sessions.

pub mod gfx;
mod screens;
pub mod servers;
mod view;
pub mod widgets;

use gfx::{Gfx, Sprite};
use mc_assets::{Assets, Lang};
use mc_client::{Account, Event, Session, SessionConfig, Translator};
use mc_platform::{Level, Platform};
use mc_protocol::packets::play;
use mc_render::{DrawList, Renderer};
use mc_world::{RegistryInfo, World, WorldShape};
use screens::Screen;
use servers::{PingState, Pinger, ServerEntry};
use view::WorldView;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Backspace,
    Delete,
    Enter,
    Escape,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    /// Opens chat in game (T on desktop).
    Chat,
}

/// Input in physical pixels. Touch taps arrive as PointerDown/PointerUp.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    PointerMove { x: f32, y: f32 },
    PointerDown { x: f32, y: f32 },
    PointerUp { x: f32, y: f32 },
    PointerLeave,
    Scroll { lines: f32 },
    Text(String),
    Key(Key),
}

pub struct AppConfig {
    pub data_dir: PathBuf,
    /// False on iOS, where apps must not quit themselves.
    pub allow_quit: bool,
    /// Touch devices get on-screen chat/pause buttons in game.
    pub touch: bool,
}

/// A connection and the world state it feeds.
pub(crate) struct Game {
    session: Session,
    pub address: String,
    pub joined: bool,
    pub terrain_ready: bool,
    pub registry: RegistryInfo,
    pub world: World,
    pub pos: Option<[f64; 3]>,
    pub chat: Vec<(String, Instant)>,
    pub dimension: String,
    /// Camera rotation in degrees (Minecraft convention); set by server teleports and dragging.
    pub yaw: f32,
    pub pitch: f32,
    rot_sent: (f32, f32),
    rot_sent_at: Instant,
}

pub struct App {
    pub(crate) platform: Arc<dyn Platform>,
    pub(crate) cfg: AppConfig,
    pub(crate) gfx: Gfx,
    pub(crate) lang: Arc<Lang>,
    pub(crate) screen: Screen,
    pub(crate) servers: Vec<ServerEntry>,
    pub(crate) pings: Vec<(PingState, Option<Sprite>)>,
    ping_generation: u64,
    pinger: Pinger,
    pub(crate) username: String,
    pub(crate) last_direct: String,
    pub(crate) game: Option<Game>,
    pub(crate) gui_w: f32,
    pub(crate) gui_h: f32,
    scale: f32,
    pub(crate) mouse: Option<(f32, f32)>,
    start: Instant,
    last_frame: Instant,
    pub(crate) splash: String,
    pub(crate) spin: f32,
    pub(crate) has_panorama: bool,
    quit: bool,
    pub(crate) last_click: Option<(Instant, usize)>,
    /// Diagnostics shown on touch devices: proves frames advance and taps arrive.
    pub(crate) frames: u64,
    pub(crate) taps: u64,
    /// Chunks; sent to the server in Client Information.
    pub(crate) render_distance: i32,
    pub(crate) view: WorldView,
    /// Pointer position (GUI px) while dragging to look around in game.
    look_drag: Option<(f32, f32)>,
    /// Last frame's renderer statistics and smoothed frame rate, for the debug overlay.
    pub(crate) world_stats: mc_render::WorldStats,
    pub(crate) fps: f32,
}

/// Vanilla's automatic GUI scale: the largest integer keeping at least 320x240 GUI pixels.
pub fn gui_scale(w: u32, h: u32) -> u32 {
    let mut s = 1;
    while s < w && s < h && w / (s + 1) >= 320 && h / (s + 1) >= 240 {
        s += 1;
    }
    s
}

impl App {
    pub fn new(assets: &Assets, renderer: &mut Renderer, platform: Arc<dyn Platform>, cfg: AppConfig) -> Result<App, String> {
        let gfx = Gfx::load(assets, renderer)?;
        let lang = Arc::new(assets.lang()?);
        let has_panorama = load_panorama(assets, renderer);
        let view = WorldView::new(assets, renderer, &*platform);
        let splashes = assets.splashes();
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() as usize);
        let splash = splashes.get(seed % splashes.len().max(1)).cloned().unwrap_or_default();
        let servers = servers::load(&servers::servers_path(&cfg.data_dir));
        let opts = load_options(&cfg.data_dir);
        let username = opts.iter().find(|(k, _)| k == "username").map_or("Player".to_owned(), |(_, v)| v.clone());
        let last_direct = opts.iter().find(|(k, _)| k == "lastServer").map_or(String::new(), |(_, v)| v.clone());
        let render_distance = opts
            .iter()
            .find(|(k, _)| k == "renderDistance")
            .and_then(|(_, v)| v.parse().ok())
            .unwrap_or(8i32)
            .clamp(2, 32);
        platform.log(Level::Info, &format!("loaded assets; {} saved servers; panorama: {has_panorama}", servers.len()));
        Ok(App {
            platform,
            cfg,
            gfx,
            lang,
            screen: Screen::Title,
            servers,
            pings: Vec::new(),
            ping_generation: 0,
            pinger: Pinger::default(),
            username,
            last_direct,
            game: None,
            gui_w: 320.0,
            gui_h: 240.0,
            scale: 1.0,
            mouse: None,
            start: Instant::now(),
            last_frame: Instant::now(),
            splash,
            spin: 0.0,
            has_panorama,
            quit: false,
            last_click: None,
            frames: 0,
            taps: 0,
            render_distance,
            view,
            look_drag: None,
            world_stats: Default::default(),
            fps: 0.0,
        })
    }

    pub fn wants_quit(&self) -> bool {
        self.quit
    }

    /// True while a text field or chat has focus (iOS shows the keyboard).
    pub fn wants_text_input(&self) -> bool {
        self.screen.has_focused_field()
    }

    pub(crate) fn tr(&self, key: &str) -> String {
        self.lang.get(key)
    }

    pub(crate) fn time_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    pub fn input(&mut self, ev: Input) {
        let to_gui = |x: f32, y: f32, s: f32| (x / s, y / s);
        match ev {
            Input::PointerMove { x, y } => {
                let (gx, gy) = to_gui(x, y, self.scale);
                self.mouse = Some((gx, gy));
                if let (Some((lx, ly)), Some(g)) = (self.look_drag, &mut self.game) {
                    // Half a degree per GUI pixel: a full-width drag turns roughly 180 degrees.
                    g.yaw = (g.yaw + (gx - lx) * 0.5).rem_euclid(360.0);
                    g.pitch = (g.pitch + (gy - ly) * 0.5).clamp(-90.0, 90.0);
                    self.look_drag = Some((gx, gy));
                }
            }
            Input::PointerLeave => self.mouse = None,
            Input::PointerDown { x, y } => {
                let (gx, gy) = to_gui(x, y, self.scale);
                self.taps += 1;
                if self.taps <= 20 {
                    self.platform.log(Level::Info, &format!("tap {} at {x:.0},{y:.0} px = {gx:.1},{gy:.1} gui (scale {})", self.taps, self.scale));
                }
                self.mouse = Some((gx, gy));
                if matches!(self.screen, Screen::Game) && !self.button_at(gx, gy) {
                    self.look_drag = Some((gx, gy));
                } else {
                    self.click(gx, gy);
                }
            }
            Input::PointerUp { .. } => self.look_drag = None,
            Input::Scroll { lines } => self.scroll(lines),
            Input::Text(t) => self.text(&t),
            Input::Key(k) => self.key(k),
        }
    }

    /// Advance and draw one frame for a framebuffer of `w` x `h` physical pixels.
    pub fn frame(&mut self, renderer: &mut Renderer, w: u32, h: u32) -> DrawList {
        self.frames += 1;
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().min(0.25);
        self.last_frame = now;
        let s = gui_scale(w.max(1), h.max(1));
        self.scale = s as f32;
        self.gui_w = w as f32 / self.scale;
        self.gui_h = h as f32 / self.scale;
        // Vanilla: 0.1 degrees per tick.
        self.spin = (self.spin + dt * 20.0 * 0.1) % 360.0;
        if dt > 0.0 {
            self.fps = self.fps * 0.95 + (1.0 / dt) * 0.05;
        }
        self.world_stats = renderer.world_stats();
        self.poll_pings(renderer);
        self.poll_game(renderer);
        let mut d = DrawList::new(self.gui_w, self.gui_h);
        if let Some(g) = self.game.as_ref().filter(|g| g.terrain_ready) {
            if matches!(self.screen, Screen::Game | Screen::Pause | Screen::Chat { .. }) {
                if let Some(p) = g.pos {
                    let eye = [p[0], p[1] + 1.62, p[2]];
                    let sky = self.sky_color(g);
                    let c = |s: u32| ((sky >> s) & 0xFF) as f32 / 255.0;
                    d.clear = [c(16), c(8), c(0)];
                    d.world = Some(view::world_frame(eye, g.yaw, g.pitch, w as f32 / h.max(1) as f32, self.render_distance, sky));
                }
            }
        }
        self.draw(&mut d);
        d
    }

    /// Re-ping every saved server (Refresh, and on entering the list).
    pub(crate) fn refresh_pings(&mut self) {
        self.ping_generation += 1;
        self.pings = self.servers.iter().map(|_| (PingState::Pinging, None)).collect();
        for (i, s) in self.servers.iter().enumerate() {
            self.pinger.ping(i, self.ping_generation, &s.ip);
        }
    }

    fn poll_pings(&mut self, renderer: &mut Renderer) {
        while let Ok(r) = self.pinger.rx.try_recv() {
            if r.generation != self.ping_generation || r.index >= self.pings.len() {
                continue;
            }
            let icon = r.favicon.map(|img| Gfx::upload_image(renderer, &img, 32.0));
            self.pings[r.index] = (r.state, icon);
        }
    }

    pub(crate) fn save_servers(&self) {
        if let Err(e) = servers::save(&servers::servers_path(&self.cfg.data_dir), &self.servers) {
            self.platform.log(Level::Warn, &format!("could not save servers: {e}"));
        }
    }

    /// Rewrite options.txt, keeping keys owned by others (e.g. the iOS launcher).
    pub(crate) fn save_options(&self) {
        let mut opts = load_options(&self.cfg.data_dir);
        for (k, v) in [("username", self.username.clone()), ("lastServer", self.last_direct.clone())] {
            match opts.iter_mut().find(|(key, _)| key == k) {
                Some(e) => e.1 = v,
                None => opts.push((k.to_owned(), v)),
            }
        }
        let text: String = opts.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
        let path = self.cfg.data_dir.join("options.txt");
        if let Err(e) = std::fs::create_dir_all(&self.cfg.data_dir).and_then(|_| std::fs::write(&path, text)) {
            self.platform.log(Level::Warn, &format!("could not save options: {e}"));
        }
    }

    pub(crate) fn request_quit(&mut self) {
        if self.cfg.allow_quit {
            self.quit = true;
        }
    }

    /// Start connecting to `address` (host[:port]).
    pub(crate) fn connect(&mut self, address: &str) {
        let (host, port) = match mc_client::parse_address(address) {
            Ok(v) => v,
            Err(e) => {
                self.screen = Screen::Disconnected { title: self.tr("connect.failed"), reason: e };
                return;
            }
        };
        let lang = self.lang.clone();
        let mut cfg = SessionConfig::new(&host, port, Account::offline(&self.username));
        cfg.client_info.view_distance = self.render_distance as i8;
        cfg.translator = Some(Translator(Arc::new(move |key, args| {
            let a: Vec<&str> = args.iter().map(String::as_str).collect();
            lang.format(key, &a)
        })));
        let session = Session::start(cfg, self.platform.clone());
        self.game = Some(Game {
            session,
            address: address.to_owned(),
            joined: false,
            terrain_ready: false,
            registry: RegistryInfo::default(),
            world: World::new(WorldShape::OVERWORLD, 8),
            pos: None,
            chat: Vec::new(),
            dimension: String::new(),
            yaw: 0.0,
            pitch: 0.0,
            rot_sent: (0.0, 0.0),
            rot_sent_at: Instant::now(),
        });
        self.screen = Screen::Connecting { status: self.tr("connect.connecting") };
    }

    pub(crate) fn disconnect(&mut self) {
        if let Some(mut g) = self.game.take() {
            g.session.stop();
        }
    }

    pub(crate) fn send_chat(&mut self, msg: &str) {
        let Some(g) = &self.game else { return };
        let msg = msg.trim();
        if msg.is_empty() {
            return;
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let (ts, salt) = (now.as_millis() as i64, now.subsec_nanos() as i64 ^ 0x5DEECE66D);
        let r = match msg.strip_prefix('/') {
            Some(cmd) => g.session.send(&play::ChatCommand { command: cmd.chars().take(256).collect(), timestamp: ts, salt }),
            None => g.session.send(&play::ChatMessage { message: msg.chars().take(256).collect(), timestamp: ts, salt }),
        };
        if let Err(e) = r {
            self.platform.log(Level::Warn, &format!("chat send failed: {e}"));
        }
    }

    fn poll_game(&mut self, renderer: &mut Renderer) {
        let Some(g) = &mut self.game else { return };
        let mut ended = None;
        while let Some(ev) = g.session.try_event() {
            match ev {
                Event::LoggedIn { .. } => {
                    if let Screen::Connecting { status } = &mut self.screen {
                        *status = self.lang.get("connect.joining");
                    }
                }
                Event::Registries { codec } => {
                    g.registry = RegistryInfo::from_codec(&codec);
                    self.view.set_registry(&g.registry);
                }
                Event::Joined { dimension, dimension_type, view_distance, .. } => {
                    g.joined = true;
                    g.dimension = dimension;
                    self.view.reset(renderer);
                    g.world = World::new(g.registry.shape(&dimension_type).unwrap_or(WorldShape::OVERWORLD), view_distance);
                    if let Screen::Connecting { status } = &mut self.screen {
                        *status = self.lang.get("multiplayer.downloadingTerrain");
                    }
                }
                Event::Respawned { dimension, dimension_type } => {
                    g.dimension = dimension;
                    g.world.reset(g.registry.shape(&dimension_type).unwrap_or(WorldShape::OVERWORLD));
                    g.terrain_ready = false;
                    self.view.reset(renderer);
                }
                Event::Teleported { pos, rot } => {
                    g.pos = Some(pos);
                    g.yaw = rot[0];
                    g.pitch = rot[1];
                    g.rot_sent = (rot[0], rot[1]);
                }
                Event::CenterChunk { x, z } => g.world.set_center(x, z),
                Event::ChunkLoaded { body, .. } => {
                    if let Err(e) = g.world.load_chunk(&body) {
                        self.platform.log(Level::Warn, &format!("chunk parse failed: {e}"));
                    }
                }
                Event::ChunkUnloaded { x, z } => g.world.unload(x, z),
                Event::BlockUpdate { body } => {
                    let _ = g.world.apply_block_update(&body);
                }
                Event::SectionUpdate { body } => {
                    let _ = g.world.apply_section_update(&body);
                }
                Event::LightUpdate { body } => {
                    let _ = g.world.apply_light_update(&body);
                }
                Event::Chat { text, overlay } => {
                    if !overlay {
                        g.push_chat(text);
                    }
                }
                Event::PlayerChat { chat_type, sender, content, target } => {
                    let (key, args) = g.registry.chat_args(chat_type, &sender, &content, target.as_deref());
                    let args: Vec<&str> = args.iter().map(String::as_str).collect();
                    g.push_chat(self.lang.format(&key, &args));
                }
                Event::Health { health, .. } => {
                    // No death screen yet: respawn straight away.
                    if health <= 0.0 {
                        let _ = g.session.respawn();
                    }
                }
                Event::Disconnected { reason } => ended = Some(reason),
            }
        }
        if let Some(p) = g.pos {
            let center = ((p[0].floor() as i32) >> 4, (p[2].floor() as i32) >> 4);
            self.view.update(&mut g.world, renderer, center);
        }
        // Tell the server where we look (vanilla sends rotation at most once per tick).
        if (g.yaw, g.pitch) != g.rot_sent && g.rot_sent_at.elapsed() >= Duration::from_millis(50) && g.pos.is_some() {
            let _ = g.session.send(&play::SetPlayerRotation { yaw: g.yaw, pitch: g.pitch, on_ground: true });
            g.rot_sent = (g.yaw, g.pitch);
            g.rot_sent_at = Instant::now();
        }
        // Vanilla leaves "Loading terrain..." once the player's chunk is present.
        if g.joined && !g.terrain_ready {
            if let Some(p) = g.pos {
                if g.world.chunk((p[0].floor() as i32) >> 4, (p[2].floor() as i32) >> 4).is_some() {
                    g.terrain_ready = true;
                    if matches!(self.screen, Screen::Connecting { .. }) {
                        self.screen = Screen::Game;
                    }
                }
            }
        }
        if let Some(reason) = ended {
            let was_joined = g.joined;
            self.game = None;
            self.view.reset(renderer);
            if !matches!(self.screen, Screen::Multiplayer { .. } | Screen::Title) {
                let title = if was_joined { self.tr("disconnect.lost") } else { self.tr("connect.failed") };
                self.screen = Screen::Disconnected { title, reason };
            }
        }
    }
}

impl App {
    /// The sky colour of the biome the player stands in (plains blue if unknown).
    fn sky_color(&self, g: &Game) -> u32 {
        let Some(p) = g.pos else { return 0x78A7FF };
        let (x, y, z) = (p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32);
        g.world
            .chunk(x >> 4, z >> 4)
            .map(|c| c.biome((x & 15) as usize, y, (z & 15) as usize))
            .and_then(|b| g.registry.biome_climate.get(b as usize))
            .map_or(0x78A7FF, |c| c.sky_color)
    }
}

impl Game {
    fn push_chat(&mut self, text: String) {
        self.chat.push((text, Instant::now()));
        if self.chat.len() > 100 {
            self.chat.remove(0);
        }
    }
}

fn load_panorama(assets: &Assets, r: &mut Renderer) -> bool {
    let faces: Vec<_> = (0..6).filter_map(|i| assets.texture(&format!("gui/title/background/panorama_{i}"))).collect();
    if faces.len() != 6 || faces.iter().any(|f| f.width <= 4) {
        return false;
    }
    r.set_panorama(std::array::from_fn(|i| (faces[i].width, faces[i].height, faces[i].rgba.as_slice())));
    true
}

fn load_options(dir: &std::path::Path) -> Vec<(String, String)> {
    std::fs::read_to_string(dir.join("options.txt"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned())))
        .collect()
}

/// How long chat lines stay visible when chat is closed (vanilla: 200 ticks).
pub(crate) const CHAT_FADE: Duration = Duration::from_secs(10);

#[cfg(test)]
mod tests {
    use super::gui_scale;

    #[test]
    fn vanilla_gui_scale() {
        assert_eq!(gui_scale(854, 480), 2);
        assert_eq!(gui_scale(1920, 1080), 4);
        assert_eq!(gui_scale(2732, 2048), 8, "12.9-inch iPad Pro landscape");
        assert_eq!(gui_scale(2048, 2732), 6, "12.9-inch iPad Pro portrait");
        assert_eq!(gui_scale(300, 200), 1);
    }
}
