//! The client application shared by the desktop window and the iOS shell: vanilla-style
//! menus drawn from the user's jar, the server list, and the connection flow.
//! Platform front-ends feed `Input`s and call `frame`; they never see screens or sessions.

mod block_entities;
mod controls;
mod entities;
mod env;
pub mod gfx;
mod hand;
mod interact;
mod screens;
pub mod servers;
mod view;
mod weather;
pub mod widgets;

use gfx::{Gfx, Sprite};
use mc_assets::{Assets, Lang};
use mc_client::{Account, Event, Session, SessionConfig, Translator};
use mc_input::pojav::{Gamepad, PojavControls};
pub use mc_input::GameKey;
use mc_input::Keys;
use mc_physics::{Outgoing, Player};
use mc_platform::{Level, Platform};
use mc_protocol::packets::play;
use mc_render::{DrawList, Renderer};
use mc_world::{RegistryInfo, World, WorldShape};
use screens::Screen;
use servers::{PingState, Pinger, ServerEntry};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use view::WorldView;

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
    /// Toggles the debug overlay (F3).
    Debug,
    /// Selects a hotbar slot, 0..8 (number keys 1-9).
    Hotbar(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchPhase {
    Began,
    Moved,
    Ended,
    Cancelled,
}

/// Input in physical pixels. Touch taps arrive as PointerDown/PointerUp.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    PointerMove {
        x: f32,
        y: f32,
    },
    PointerDown {
        x: f32,
        y: f32,
    },
    PointerUp {
        x: f32,
        y: f32,
    },
    PointerLeave,
    Scroll {
        lines: f32,
    },
    Text(String),
    Key(Key),
    /// A finger on a touch screen (several can be down at once).
    Touch {
        id: u64,
        phase: TouchPhase,
        x: f32,
        y: f32,
    },
    /// A movement key went down or up.
    GameKey {
        key: GameKey,
        down: bool,
    },
    /// Relative mouse motion in pixels while the cursor is captured (desktop).
    MouseLook {
        dx: f32,
        dy: f32,
    },
    /// Mouse button while the cursor is captured: left attacks, right uses.
    MouseButton {
        right: bool,
        down: bool,
    },
    /// A mouse button over a screen (0 left, 1 right, 2 middle), at physical pixels.
    PointerButton {
        x: f32,
        y: f32,
        button: u8,
    },
    PointerRelease {
        x: f32,
        y: f32,
        button: u8,
    },
    /// A key binding pressed (E, Q, F, F5, middle click).
    Action(GameAction),
    /// Tab held or released: the player list.
    PlayerList(bool),
}

/// Key bindings beyond movement, handled like `Minecraft.handleKeybinds`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameAction {
    Inventory,
    CameraType,
    /// Drop one item (Q); `DropStack` with Ctrl.
    Drop,
    DropStack,
    SwapHands,
    PickBlock,
}

pub struct AppConfig {
    pub data_dir: PathBuf,
    /// False on iOS, where apps must not quit themselves.
    pub allow_quit: bool,
    /// Touch devices get PojavLauncher's on-screen controls.
    pub touch: bool,
    /// Physical pixels per point (UIKit's screen scale); 1 on the desktop.
    pub ui_scale: f32,
    /// Where to download the files vanilla keeps outside the jar (panorama, sounds),
    /// if they should be downloaded.
    pub asset_downloads: Option<PathBuf>,
    /// An existing Minecraft or PojavLauncher folder the user picked: its control layouts
    /// and server list are used.
    pub game_dir: Option<mc_assets::gamedir::GameDir>,
}

/// A connection and the world state it feeds.
pub(crate) struct Game {
    session: Session,
    pub address: String,
    pub joined: bool,
    pub terrain_ready: bool,
    pub registry: RegistryInfo,
    pub world: World,
    pub chat: Vec<(String, Instant)>,
    pub dimension: String,
    pub dimension_type: String,
    pub entity_id: i32,
    /// The local player, once the server has positioned it.
    pub player: Option<Player>,
    pub game_mode: u8,
    abilities: Option<play::CPlayerAbilities>,
    pub food: i32,
    /// Unspent frame time towards the next 50 ms tick.
    tick_acc: f32,
    /// Smoothed camera eye height (vanilla `Camera.eyeHeight`), this and last tick.
    eye: (f32, f32),
    pub interact: interact::Interaction,
    /// The player's inventory window (46 slots: crafting, armor, main, hotbar 36..45, offhand).
    pub inventory: Vec<Option<play::Slot>>,
    /// Selected hotbar slot and the one the server was last told about.
    pub selected: u8,
    selected_sent: u8,
    pub health: f32,
    pub entities: entities::Entities,
    pub block_entities: block_entities::BlockEntities,
    /// The first-person hand.
    hand: hand::Hand,
    /// Item models for the hand and dropped items.
    item_models: hand::ItemModels,
    /// The player's `generic.attack_speed` (attack cooldown of the hand).
    attack_speed: f64,
    /// The player's UUID (default skin in the hand).
    uuid: u128,
    /// Time of day and weather.
    pub env: env::Env,
    /// The hashed world seed from Login/Respawn (`BiomeManager` zoom).
    pub hashed_seed: i64,
    /// Client ticks run since the last frame (to step texture animations).
    pending_ticks: u32,
}

/// Weather vertices as bytes for the renderer.
fn weather_bytes(v: &[weather::WeatherVertex]) -> Vec<u8> {
    // SAFETY: WeatherVertex is #[repr(C)] f32/u8/u16 arrays (28 bytes) without padding.
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
        .to_vec()
}

impl Game {
    /// Light and sky facts of the current dimension type (overworld if unknown).
    pub fn dimension_render(&self) -> mc_world::DimensionRender {
        self.registry
            .dimension_render
            .get(&self.dimension_type)
            .cloned()
            .unwrap_or_default()
    }

    pub fn pos(&self) -> Option<[f64; 3]> {
        self.player.as_ref().map(|p| p.pos)
    }

    /// Push game mode, abilities, food and dimension facts into the physics player.
    fn configure_player(&mut self) {
        let ultra_warm = self.registry.ultra_warm.contains(&self.dimension_type);
        let Some(p) = &mut self.player else { return };
        p.spectator = self.game_mode == 3;
        p.food = self.food;
        p.min_y = self.world.shape.min_y;
        p.ultra_warm = ultra_warm;
        if let Some(a) = self.abilities {
            use play::CPlayerAbilities as A;
            p.abilities = mc_physics::Abilities {
                invulnerable: a.flags & A::INVULNERABLE != 0,
                flying: a.flags & A::FLYING != 0,
                may_fly: a.flags & A::MAY_FLY != 0,
                instabuild: a.flags & A::INSTABUILD != 0,
                flying_speed: a.flying_speed,
                walking_speed: a.walking_speed,
            };
        }
    }

    fn send_outgoing(&self, o: Outgoing) {
        if std::env::var_os("MCRS_TRACE_MOVES").is_some() {
            eprintln!("send {o:?}");
        }
        let s = &self.session;
        let r = match o {
            Outgoing::Position { pos, on_ground } => s.send(&play::SetPlayerPosition {
                x: pos[0],
                y: pos[1],
                z: pos[2],
                on_ground,
            }),
            Outgoing::PositionRotation {
                pos,
                yaw,
                pitch,
                on_ground,
            } => s.send(&play::SetPlayerPositionRotation {
                x: pos[0],
                y: pos[1],
                z: pos[2],
                yaw,
                pitch,
                on_ground,
            }),
            Outgoing::Rotation {
                yaw,
                pitch,
                on_ground,
            } => s.send(&play::SetPlayerRotation {
                yaw,
                pitch,
                on_ground,
            }),
            Outgoing::OnGround(g) => s.send(&play::SetPlayerOnGround(g)),
            Outgoing::Command(action) => s.send(&play::PlayerCommand {
                entity_id: self.entity_id,
                action,
                data: 0,
            }),
            Outgoing::Abilities(flags) => s.send(&play::SPlayerAbilities(flags)),
        };
        let _ = r;
    }
}

pub struct App {
    /// The user's jar, kept for lazily loaded resources (item icons).
    assets: Arc<Assets>,
    /// Item icons by item id, rendered on first use.
    pub(crate) icons: std::collections::HashMap<i32, Option<Sprite>>,
    /// Entity textures by path (under `textures/`), uploaded on first use.
    entity_textures: std::collections::HashMap<String, Option<u32>>,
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
    /// Held movement keys (as the keyboard has them; read only while playing).
    keys: Keys,
    /// PojavLauncher's touch controls.
    pub(crate) controls: PojavControls,
    /// A game controller, through Pojav's mapping.
    pub(crate) gamepad: Gamepad,
    /// Tab: the player list is shown.
    pub(crate) player_list_held: bool,
    /// The keyboard was asked for with Pojav's keyboard button or gesture.
    pub(crate) keyboard_forced: bool,
    /// Haptic taps for the shell to play: bit 0 light, bit 1 medium.
    pub(crate) haptics: u8,
    pub(crate) show_debug: bool,
    /// Attack/use clicks and held buttons from the mouse and touch gestures, for the next tick.
    buttons: interact::Buttons,
    /// Last frame's renderer statistics and smoothed frame rate, for the debug overlay.
    pub(crate) world_stats: mc_render::WorldStats,
    pub(crate) fps: f32,
    /// Asset download in progress (or finished), and whether its index was taken up.
    pub(crate) downloads: Option<std::sync::Arc<mc_assets::download::Progress>>,
    downloads_indexed: bool,
}

/// HTTPS through the platform, for threads that need to own it.
struct PlatformHttp(Arc<dyn Platform>);

impl mc_platform::HttpClient for PlatformHttp {
    fn send(&self, req: &mc_platform::HttpRequest) -> Result<mc_platform::HttpResponse, String> {
        self.0
            .http()
            .ok_or_else(|| "no HTTPS on this platform".to_owned())?
            .send(req)
    }
}

/// One game tick.
const TICK: f32 = 0.05;

/// Vanilla's automatic GUI scale: the largest integer keeping at least 320x240 GUI pixels.
pub fn gui_scale(w: u32, h: u32) -> u32 {
    let mut s = 1;
    while s < w && s < h && w / (s + 1) >= 320 && h / (s + 1) >= 240 {
        s += 1;
    }
    s
}

impl App {
    pub fn new(
        assets: Arc<Assets>,
        renderer: &mut Renderer,
        platform: Arc<dyn Platform>,
        cfg: AppConfig,
    ) -> Result<App, String> {
        let gfx = Gfx::load(&assets, renderer)?;
        let lang = Arc::new(assets.lang()?);
        let has_panorama = load_panorama(&assets, renderer);
        let view = WorldView::new(&assets, renderer, &*platform);
        let tex = |n: &str| assets.texture(&format!("environment/{n}"));
        if let (Some(rain), Some(snow)) = (tex("rain"), tex("snow")) {
            renderer.set_weather_textures(
                (rain.width, rain.height, &rain.rgba),
                (snow.width, snow.height, &snow.rgba),
            );
        }
        if let (Some(sun), Some(moon), Some(clouds), Some(end)) = (
            tex("sun"),
            tex("moon_phases"),
            tex("clouds"),
            tex("end_sky"),
        ) {
            renderer.init_sky(
                (sun.width, sun.height, &sun.rgba),
                (moon.width, moon.height, &moon.rgba),
                (clouds.width, clouds.height, &clouds.rgba),
                (end.width, end.height, &end.rgba),
            );
        }
        let splashes = assets.splashes();
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos() as usize);
        let splash = splashes
            .get(seed % splashes.len().max(1))
            .cloned()
            .unwrap_or_default();
        let ours = servers::servers_path(&cfg.data_dir);
        // The picked folder's server list, the first time (ours is kept separately after).
        if let Some(theirs) = cfg.game_dir.as_ref().and_then(|g| g.servers.as_ref()) {
            if !ours.exists() {
                let copied = std::fs::create_dir_all(&cfg.data_dir)
                    .and_then(|_| std::fs::copy(theirs, &ours));
                platform.log(
                    Level::Info,
                    &format!("server list from {}: {copied:?}", theirs.display()),
                );
            }
        }
        let servers = servers::load(&ours);
        let dirs = controls::controlmap_dirs(
            &cfg.data_dir,
            cfg.game_dir.as_ref().and_then(|g| g.controlmap.as_deref()),
        );
        let mut log = |m: String| platform.log(Level::Info, &m);
        let layout = controls::load_layout(&dirs, &mut log);
        let gamepad = controls::load_gamepad(&dirs, &mut log);
        let opts = load_options(&cfg.data_dir);
        let username = opts
            .iter()
            .find(|(k, _)| k == "username")
            .map_or("Player".to_owned(), |(_, v)| v.clone());
        let last_direct = opts
            .iter()
            .find(|(k, _)| k == "lastServer")
            .map_or(String::new(), |(_, v)| v.clone());
        let render_distance = opts
            .iter()
            .find(|(k, _)| k == "renderDistance")
            .and_then(|(_, v)| v.parse().ok())
            .unwrap_or(8i32)
            .clamp(2, 32);
        platform.log(
            Level::Info,
            &format!(
                "loaded assets; {} saved servers; panorama: {has_panorama}",
                servers.len()
            ),
        );
        let downloads = cfg
            .asset_downloads
            .clone()
            .filter(|_| platform.http().is_some())
            .map(|dir| {
                platform.log(
                    Level::Info,
                    &format!("checking game assets in {}", dir.display()),
                );
                mc_assets::download::start(dir, Arc::new(PlatformHttp(platform.clone())))
            });
        Ok(App {
            downloads,
            downloads_indexed: false,
            assets,
            icons: std::collections::HashMap::new(),
            entity_textures: std::collections::HashMap::new(),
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
            keys: Keys::default(),
            controls: PojavControls::new(layout),
            gamepad,
            player_list_held: false,
            keyboard_forced: false,
            haptics: 0,
            show_debug: false,
            buttons: interact::Buttons::default(),
            world_stats: Default::default(),
            fps: 0.0,
        })
    }

    pub fn wants_quit(&self) -> bool {
        self.quit
    }

    /// True while a text field or chat has focus (iOS shows the keyboard).
    pub fn wants_text_input(&self) -> bool {
        self.screen.has_focused_field() || self.keyboard_forced
    }

    /// Physical pixels per point (the touch controls are laid out in points).
    pub fn set_ui_scale(&mut self, scale: f32) {
        self.cfg.ui_scale = scale;
    }

    /// The user put the on-screen keyboard away.
    pub fn keyboard_dismissed(&mut self) {
        self.keyboard_hidden();
    }

    /// Haptic taps requested since the last call: bit 0 light, bit 1 medium.
    pub fn take_haptics(&mut self) -> u8 {
        std::mem::take(&mut self.haptics)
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
            }
            Input::PointerLeave => self.mouse = None,
            Input::PointerDown { x, y } => {
                let (gx, gy) = to_gui(x, y, self.scale);
                self.taps += 1;
                if self.taps <= 20 {
                    self.platform.log(
                        Level::Info,
                        &format!(
                            "tap {} at {x:.0},{y:.0} px = {gx:.1},{gy:.1} gui (scale {})",
                            self.taps, self.scale
                        ),
                    );
                }
                self.mouse = Some((gx, gy));
                if let Some(slot) = self
                    .hotbar_slot_at(gx, gy)
                    .filter(|_| matches!(self.screen, Screen::Game))
                {
                    if let Some(g) = &mut self.game {
                        g.selected = slot;
                    }
                } else {
                    self.click(gx, gy);
                }
            }
            Input::PointerUp { .. } => {}
            Input::PointerButton { x, y, button } => {
                let (gx, gy) = to_gui(x, y, self.scale);
                self.mouse = Some((gx, gy));
                if button == 0 {
                    self.input(Input::PointerDown { x, y });
                }
            }
            Input::PointerRelease { x, y, button } => {
                if button == 0 {
                    self.input(Input::PointerUp { x, y });
                }
            }
            Input::Action(a) => self.game_action(a),
            Input::PlayerList(down) => self.player_list_held = down,
            Input::Scroll { lines } if matches!(self.screen, Screen::Game) => {
                // Inventory.swapPaint: wheel up selects the slot to the left.
                if let Some(g) = &mut self.game {
                    let d = if lines > 0.0 {
                        -1
                    } else if lines < 0.0 {
                        1
                    } else {
                        0
                    };
                    g.selected = (g.selected as i32 + d).rem_euclid(9) as u8;
                }
            }
            Input::Scroll { lines } => self.scroll(lines),
            Input::Key(Key::Hotbar(n)) => {
                if let (Some(g), true) = (&mut self.game, matches!(self.screen, Screen::Game)) {
                    g.selected = n.min(8);
                }
            }
            Input::Text(t) => self.text(&t),
            Input::Key(Key::Debug) => self.show_debug = !self.show_debug,
            Input::Key(k) => self.key(k),
            Input::Touch { id, phase, x, y } => self.touch_event(id, phase, x, y),
            Input::GameKey { key, down } => self.keys.set(key, down),
            Input::MouseLook { dx, dy } => {
                if matches!(self.screen, Screen::Game) {
                    // Vanilla at the default sensitivity (0.5): 0.15 degrees per pixel.
                    self.turn(dx * 0.15, dy * 0.15);
                }
            }
            Input::MouseButton { right, down } => {
                let playing = matches!(self.screen, Screen::Game);
                if right {
                    self.buttons.use_held = down && playing;
                    self.buttons.use_clicks += (down && playing) as u32;
                } else {
                    self.buttons.attack_held = down && playing;
                    self.buttons.attack_clicks += (down && playing) as u32;
                }
            }
        }
    }

    /// Key bindings from `Minecraft.handleKeybinds`, while playing.
    fn game_action(&mut self, a: GameAction) {
        if !matches!(self.screen, Screen::Game) {
            return;
        }
        let Some(g) = &mut self.game else { return };
        let spectator = g.game_mode == 3;
        match a {
            GameAction::Drop | GameAction::DropStack if !spectator => {
                // LocalPlayer.drop: Inventory.removeFromSelected, then the swing if anything went.
                let full = a == GameAction::DropStack;
                let slot = &mut g.inventory[36 + g.selected as usize];
                let dropped = match slot {
                    Some(s) if full || s.count <= 1 => slot.take().is_some(),
                    Some(s) => {
                        s.count -= 1;
                        true
                    }
                    None => false,
                };
                let _ = g.session.send(&play::PlayerAction {
                    status: if full { 3 } else { 4 },
                    pos: mc_protocol::codec::BlockPos { x: 0, y: 0, z: 0 },
                    face: 0,
                    sequence: 0,
                });
                if dropped {
                    g.hand.swing();
                    let _ = g.session.send(&play::SwingArm(0));
                }
            }
            GameAction::SwapHands if !spectator => {
                let _ = g.session.send(&play::PlayerAction {
                    status: 6,
                    pos: mc_protocol::codec::BlockPos { x: 0, y: 0, z: 0 },
                    face: 0,
                    sequence: 0,
                });
            }
            _ => {}
        }
    }

    /// The hotbar slot under a GUI point (vanilla's hotbar: 182x22, centred at the bottom).
    pub(crate) fn hotbar_slot_at(&self, gx: f32, gy: f32) -> Option<u8> {
        let g = self.game.as_ref()?;
        if g.game_mode == 3 {
            return None;
        }
        let x0 = (self.gui_w / 2.0).floor() - 91.0;
        let y0 = self.gui_h - 22.0;
        if gy < y0 || gx < x0 || gx >= x0 + 182.0 {
            return None;
        }
        Some((((gx - x0 - 1.0) / 20.0).floor().clamp(0.0, 8.0)) as u8)
    }

    /// Make sure the icons of the items on the hotbar are rendered and uploaded.
    fn prepare_icons(&mut self, renderer: &mut Renderer) {
        let Some(g) = &self.game else { return };
        let wanted: Vec<i32> = g.inventory[36..45]
            .iter()
            .flatten()
            .map(|s| s.item)
            .filter(|id| !self.icons.contains_key(id))
            .collect();
        for id in wanted {
            let icon = mc_world::items::item_name(id)
                .and_then(|name| mc_mesh::items::item_icon(&self.assets, name));
            self.icons
                .insert(id, icon.map(|img| Gfx::upload_image(renderer, &img, 16.0)));
        }
    }

    /// Turn the camera by degrees (positive pitch looks down), as `Entity.turn` does.
    fn turn(&mut self, dyaw: f32, dpitch: f32) {
        if let Some(p) = self.game.as_mut().and_then(|g| g.player.as_mut()) {
            p.yaw += dyaw;
            p.pitch = (p.pitch + dpitch).clamp(-90.0, 90.0);
        }
    }

    /// Set the camera rotation directly (scripted tests).
    pub fn set_rotation(&mut self, yaw: f32, pitch: f32) {
        if let Some(p) = self.game.as_mut().and_then(|g| g.player.as_mut()) {
            p.yaw = yaw;
            p.pitch = pitch.clamp(-90.0, 90.0);
        }
    }

    /// One line of player state for scripted tests and logs.
    pub fn debug_player(&self) -> Option<String> {
        let g = self.game.as_ref()?;
        let p = g.player.as_ref()?;
        Some(format!(
            "player pos {:.5} {:.5} {:.5} vel {:.5} {:.5} {:.5} yaw {:.1} pitch {:.1} on_ground {} sprinting {} crouching {} flying {} in_water {} game_mode {} below {} feet {} support {:?} target {:?}",
            p.pos[0],
            p.pos[1],
            p.pos[2],
            p.vel[0],
            p.vel[1],
            p.vel[2],
            p.yaw,
            p.pitch,
            p.on_ground,
            p.sprinting,
            p.is_crouching(),
            p.abilities.flying,
            p.is_in_water(),
            g.game_mode,
            g.world.block(p.pos[0].floor() as i32, p.pos[1].floor() as i32 - 1, p.pos[2].floor() as i32),
            g.world.block(p.pos[0].floor() as i32, p.pos[1].floor() as i32, p.pos[2].floor() as i32),
            p.supporting_block(),
            g.interact.target.map(|t| (t.pos, t.face)),
        ))
    }

    /// Whether the desktop should capture the mouse (in game, not on a touch device).
    pub fn wants_mouse_grab(&self) -> bool {
        !self.cfg.touch
            && matches!(self.screen, Screen::Game)
            && self.game.as_ref().is_some_and(|g| g.terrain_ready)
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
        self.poll_downloads(renderer);
        self.poll_pings(renderer);
        self.poll_game(renderer);
        if let Some(g) = &mut self.game {
            // Textures animate once per client tick (TextureManager.tick); upload once per frame.
            self.view.tick_animations(renderer, g.pending_ticks);
            g.pending_ticks = 0;
        }
        self.tick_game(dt);
        self.prepare_icons(renderer);
        let mut d = DrawList::new(self.gui_w, self.gui_h);
        let mut entity_meshes = None;
        if let Some(g) = self.game.as_ref().filter(|g| g.terrain_ready) {
            if matches!(
                self.screen,
                Screen::Game | Screen::Pause | Screen::Chat { .. }
            ) {
                if let Some(p) = &g.player {
                    // Interpolate between the last two ticks, like vanilla's partial tick.
                    let k = (g.tick_acc / TICK).clamp(0.0, 1.0) as f64;
                    let lerp = |a: f64, b: f64| a + (b - a) * k;
                    let eye_h = g.eye.1 + (g.eye.0 - g.eye.1) * k as f32;
                    let eye = [
                        lerp(p.old_pos[0], p.pos[0]),
                        lerp(p.old_pos[1], p.pos[1]) + eye_h as f64,
                        lerp(p.old_pos[2], p.pos[2]),
                    ];
                    let dim = g.dimension_render();
                    let partial = k as f32;
                    let (ys, yc) = p.yaw.to_radians().sin_cos();
                    let (ps, pc) = p.pitch.to_radians().sin_cos();
                    let fog_in = env::FogInput {
                        camera: eye,
                        look: [-ys * pc, -ps, yc * pc],
                        render_distance: self.render_distance,
                        min_y: g.world.shape.min_y,
                        flat: false,
                    };
                    let fluid = env::camera_fluid(&g.world, eye);
                    let fog = env::fog(
                        &g.world,
                        &g.registry,
                        &dim,
                        &g.env,
                        partial,
                        &fog_in,
                        fluid,
                        g.game_mode == 3,
                    );
                    d.clear = fog.color;
                    let mut frame = view::world_frame(
                        eye,
                        p.yaw,
                        p.pitch,
                        w as f32 / h.max(1) as f32,
                        self.render_distance,
                        &fog,
                        &view::bob_view(p.walk_dist, p.old_walk_dist, p.bob, p.old_bob, partial),
                    );
                    // LightTexture uses the sky darkening at partial tick 1.
                    let darken = env::sky_darken(
                        g.env.time_of_day(&dim),
                        g.env.rain_level(1.0),
                        g.env.thunder_level(1.0),
                    );
                    frame.lightmap = Some(env::lightmap(
                        &dim,
                        darken,
                        g.env.flicker,
                        0.5,
                        g.env.sky_flash > 0,
                    ));
                    let (rain, snow) = weather::build(
                        &g.world,
                        &g.registry,
                        g.hashed_seed,
                        eye,
                        g.env.ticks,
                        partial,
                        g.env.rain_level(partial),
                    );
                    frame.weather = [weather_bytes(&rain), weather_bytes(&snow)];
                    // renderSky draws nothing from inside lava or powder snow.
                    let sky_hidden = matches!(fluid, env::FogType::Lava | env::FogType::PowderSnow);
                    if dim.effects == "minecraft:the_end" && !sky_hidden {
                        frame.sky = Some(mc_render::SkyFrame {
                            sky_color: [0.0; 3],
                            sunrise: None,
                            time_of_day: 0.0,
                            moon_phase: 0,
                            star_brightness: 0.0,
                            rain: 0.0,
                            below_horizon: false,
                            end: true,
                        });
                    }
                    if dim.effects == "minecraft:overworld" && !sky_hidden {
                        let tod = g.env.time_of_day(&dim);
                        let rain = g.env.rain_level(partial);
                        frame.sky = Some(mc_render::SkyFrame {
                            sky_color: env::sky_color(
                                &g.world,
                                &g.registry,
                                eye,
                                tod,
                                rain,
                                g.env.thunder_level(partial),
                                g.env.flash(partial),
                            ),
                            sunrise: env::sunrise_color(tod),
                            time_of_day: tod,
                            moon_phase: g.env.moon_phase(&dim) as u32,
                            star_brightness: env::star_brightness(tod),
                            rain,
                            // ClientLevelData.getHorizonHeight: 63 outside superflat worlds.
                            below_horizon: eye[1] < 63.0,
                            end: false,
                        });
                        frame.clouds = Some(mc_render::CloudFrame {
                            camera: eye,
                            ticks: g.env.ticks as f32 + partial,
                            height: 192.0,
                            color: env::cloud_color(tod, rain, g.env.thunder_level(partial)),
                        });
                    }
                    if matches!(self.screen, Screen::Game) {
                        // GameRenderer.pick: from the interpolated eye (entity eye height, not the camera's).
                        let at = [
                            lerp(p.old_pos[0], p.pos[0]),
                            lerp(p.old_pos[1], p.pos[1]) + p.eye_height() as f64,
                            lerp(p.old_pos[2], p.pos[2]),
                        ];
                        if let Some(hit) = mc_physics::clip::pick(
                            &g.world,
                            at,
                            p.pitch,
                            p.yaw,
                            interact::reach(g.game_mode),
                        ) {
                            frame.outline = view::outline_boxes(&g.world, hit.pos, eye);
                        }
                    }
                    let mut meshes: Vec<(String, bool, Vec<u8>)> = Vec::new();
                    let mut add =
                        |texture: &str,
                         translucent: bool,
                         verts: &[mc_mesh::entity::EntityVertex]| {
                            // SAFETY: EntityVertex is #[repr(C)] f32/u8 arrays (24 bytes) without padding.
                            let bytes = unsafe {
                                std::slice::from_raw_parts(
                                    verts.as_ptr() as *const u8,
                                    std::mem::size_of_val(verts),
                                )
                            };
                            // Opaque batches merge by texture; blended ones keep their order
                            // (banner patterns stack in the order they were added).
                            let found = if translucent {
                                meshes.last_mut().filter(|m| m.1 && m.0 == texture)
                            } else {
                                meshes.iter_mut().find(|m| !m.1 && m.0 == texture)
                            };
                            match found {
                                Some(m) => m.2.extend_from_slice(bytes),
                                None => {
                                    meshes.push((texture.to_owned(), translucent, bytes.to_vec()))
                                }
                            }
                        };
                    let lightmap = frame.lightmap.as_deref().unwrap_or(&[]);
                    let darken = env::sky_darken_levels(
                        g.env.time_of_day(&dim),
                        g.env.rain_level(1.0),
                        g.env.thunder_level(1.0),
                    );
                    g.entities.draw(
                        &g.world,
                        lightmap,
                        eye,
                        k as f32,
                        &frame.view_proj,
                        (darken, dim.ambient_light),
                        (&g.item_models, &self.assets),
                        [p.yaw, p.pitch],
                        &mut add,
                    );
                    g.block_entities.draw(
                        &g.world,
                        lightmap,
                        eye,
                        g.env.game_time,
                        k as f32,
                        &frame.view_proj,
                        Some(&self.gfx.font),
                        &mut add,
                    );
                    // GameRenderer.renderItemInHand: not in spectator mode.
                    let mut hand_meshes: Vec<(String, bool, Vec<u8>)> = Vec::new();
                    if g.game_mode != 3 {
                        let (skin, model) = mc_mesh::entity::default_skin(g.uuid);
                        let light =
                            entities::light_at(&g.world, lightmap, eye_feet(p, k), p.eye_height());
                        g.hand.draw(
                            &g.item_models,
                            &self.assets,
                            (&skin, model),
                            light,
                            p.yaw,
                            p.pitch,
                            partial,
                            &mut |texture, translucent, verts| {
                                // SAFETY: as above.
                                let bytes = unsafe {
                                    std::slice::from_raw_parts(
                                        verts.as_ptr() as *const u8,
                                        std::mem::size_of_val(verts),
                                    )
                                };
                                hand_meshes.push((texture.to_owned(), translucent, bytes.to_vec()));
                            },
                        );
                    }
                    entity_meshes = Some((frame, meshes, hand_meshes));
                }
            }
        }
        // Entity textures load on first sight (needs the renderer, so after the borrow of the game).
        if let Some((mut frame, meshes, hand_meshes)) = entity_meshes {
            let hand_from = meshes.len();
            for (i, (path, translucent, vertices)) in
                meshes.into_iter().chain(hand_meshes).enumerate()
            {
                let additive = path == "#lightning";
                let id = match self.entity_textures.get(&path) {
                    Some(id) => *id,
                    None => {
                        // Sign text uses the GUI font's glyph pages.
                        let font_page = path
                            .strip_prefix("#font/")
                            .and_then(|n| n.parse::<usize>().ok())
                            .and_then(|n| self.gfx.font.pages.get(n));
                        let id = match font_page {
                            // Lightning is untextured: one white texel.
                            _ if path == "#lightning" => {
                                renderer.upload_entity_texture(1, 1, &[255; 4])
                            }
                            Some(img) => {
                                renderer.upload_entity_texture(img.width, img.height, &img.rgba)
                            }
                            None => self.assets.texture(&path).and_then(|img| {
                                renderer.upload_entity_texture(img.width, img.height, &img.rgba)
                            }),
                        };
                        self.entity_textures.insert(path, id);
                        id
                    }
                };
                if let Some(texture) = id {
                    let batch = mc_render::EntityBatch {
                        texture,
                        vertices,
                        translucent,
                        additive,
                    };
                    if i < hand_from {
                        frame.entities.push(batch);
                    } else {
                        frame.hand.push(batch);
                    }
                }
            }
            d.world = Some(frame);
        }
        self.draw(&mut d);
        d
    }

    /// Take up downloaded assets as they arrive: the index, then the panorama.
    fn poll_downloads(&mut self, renderer: &mut Renderer) {
        use std::sync::atomic::Ordering;
        let (Some(p), Some(dir)) = (&self.downloads, &self.cfg.asset_downloads) else {
            return;
        };
        if !self.downloads_indexed && p.index_ready.load(Ordering::Acquire) {
            self.downloads_indexed = true;
            self.assets.reload_objects(dir);
        }
        if !self.has_panorama && self.downloads_indexed && p.panorama_ready.load(Ordering::Acquire)
        {
            self.has_panorama = load_panorama(&self.assets, renderer);
        }
        if p.finished.load(Ordering::Acquire) {
            match p.error.lock().unwrap().take() {
                Some(e) => self
                    .platform
                    .log(Level::Warn, &format!("asset download: {e}")),
                None => self.platform.log(Level::Info, "game assets complete"),
            }
            self.downloads = None;
        }
    }

    /// Re-ping every saved server (Refresh, and on entering the list).
    pub(crate) fn refresh_pings(&mut self) {
        self.ping_generation += 1;
        self.pings = self
            .servers
            .iter()
            .map(|_| (PingState::Pinging, None))
            .collect();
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
            self.platform
                .log(Level::Warn, &format!("could not save servers: {e}"));
        }
    }

    /// Rewrite options.txt, keeping keys owned by others (e.g. the iOS launcher).
    pub(crate) fn save_options(&self) {
        let mut opts = load_options(&self.cfg.data_dir);
        for (k, v) in [
            ("username", self.username.clone()),
            ("lastServer", self.last_direct.clone()),
        ] {
            match opts.iter_mut().find(|(key, _)| key == k) {
                Some(e) => e.1 = v,
                None => opts.push((k.to_owned(), v)),
            }
        }
        let text: String = opts.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
        let path = self.cfg.data_dir.join("options.txt");
        if let Err(e) =
            std::fs::create_dir_all(&self.cfg.data_dir).and_then(|_| std::fs::write(&path, text))
        {
            self.platform
                .log(Level::Warn, &format!("could not save options: {e}"));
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
                self.screen = Screen::Disconnected {
                    title: self.tr("connect.failed"),
                    reason: e,
                };
                return;
            }
        };
        let lang = self.lang.clone();
        let mut cfg = SessionConfig::new(&host, port, Account::offline(&self.username));
        cfg.client_info.view_distance = self.render_distance as i8;
        cfg.app_moves_player = true;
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
            chat: Vec::new(),
            dimension: String::new(),
            dimension_type: String::new(),
            entity_id: 0,
            player: None,
            game_mode: 0,
            abilities: None,
            food: 20,
            tick_acc: 0.0,
            eye: (1.62, 1.62),
            interact: interact::Interaction::default(),
            inventory: vec![None; 46],
            selected: 0,
            selected_sent: 0,
            health: 20.0,
            entities: entities::Entities::default(),
            block_entities: block_entities::BlockEntities::default(),
            hand: hand::Hand::default(),
            item_models: hand::ItemModels::default(),
            attack_speed: 4.0,
            uuid: 0,
            env: env::Env::default(),
            pending_ticks: 0,
            hashed_seed: 0,
        });
        self.screen = Screen::Connecting {
            status: self.tr("connect.connecting"),
        };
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
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let (ts, salt) = (
            now.as_millis() as i64,
            now.subsec_nanos() as i64 ^ 0x5DEECE66D,
        );
        let r = match msg.strip_prefix('/') {
            Some(cmd) => g.session.send(&play::ChatCommand {
                command: cmd.chars().take(256).collect(),
                timestamp: ts,
                salt,
            }),
            None => g.session.send(&play::ChatMessage {
                message: msg.chars().take(256).collect(),
                timestamp: ts,
                salt,
            }),
        };
        if let Err(e) = r {
            self.platform
                .log(Level::Warn, &format!("chat send failed: {e}"));
        }
    }

    fn poll_game(&mut self, renderer: &mut Renderer) {
        let Some(g) = &mut self.game else { return };
        let mut ended = None;
        while let Some(ev) = g.session.try_event() {
            match ev {
                Event::LoggedIn { uuid, .. } => {
                    g.uuid = uuid;
                    if let Screen::Connecting { status } = &mut self.screen {
                        *status = self.lang.get("connect.joining");
                    }
                }
                Event::Registries { codec } => {
                    g.registry = RegistryInfo::from_codec(&codec);
                    self.view.set_registry(&g.registry);
                }
                Event::Joined {
                    entity_id,
                    dimension,
                    dimension_type,
                    view_distance,
                    game_mode,
                    hashed_seed,
                } => {
                    self.view.set_seed(hashed_seed);
                    g.hashed_seed = hashed_seed;
                    g.joined = true;
                    g.entity_id = entity_id;
                    g.game_mode = game_mode;
                    g.player = None;
                    g.interact.reset();
                    g.entities.clear();
                    g.block_entities.clear();
                    g.hand.reset();
                    g.dimension = dimension;
                    g.dimension_type = dimension_type.clone();
                    g.env = env::Env::default();
                    self.view
                        .set_dimension(g.dimension_render().effects == "minecraft:the_nether");
                    self.view.reset(renderer);
                    g.world = World::new(
                        g.registry
                            .shape(&dimension_type)
                            .unwrap_or(WorldShape::OVERWORLD),
                        view_distance,
                    );
                    if let Screen::Connecting { status } = &mut self.screen {
                        *status = self.lang.get("multiplayer.downloadingTerrain");
                    }
                }
                Event::Respawned {
                    dimension,
                    dimension_type,
                    game_mode,
                    hashed_seed,
                } => {
                    self.view.set_seed(hashed_seed);
                    g.hashed_seed = hashed_seed;
                    g.dimension = dimension;
                    g.game_mode = game_mode;
                    g.dimension_type = dimension_type.clone();
                    self.view
                        .set_dimension(g.dimension_render().effects == "minecraft:the_nether");
                    // A new LocalPlayer, as vanilla creates on respawn; the server positions it.
                    g.player = None;
                    g.interact.reset();
                    g.entities.clear();
                    g.block_entities.clear();
                    g.hand.reset();
                    g.world.reset(
                        g.registry
                            .shape(&dimension_type)
                            .unwrap_or(WorldShape::OVERWORLD),
                    );
                    g.terrain_ready = false;
                    self.view.reset(renderer);
                }
                Event::Teleported { .. } => {}
                Event::SyncPosition(t) => {
                    let first = g.player.is_none();
                    let p = g
                        .player
                        .get_or_insert_with(|| Player::new([0.0; 3], 0.0, 0.0));
                    let reply = p.apply_teleport([t.x, t.y, t.z], t.yaw, t.pitch, t.flags);
                    self.platform.log(
                        Level::Info,
                        &format!(
                            "teleport {} to {:.3} {:.3} {:.3} flags {:#x} -> {:.3} {:.3} {:.3}",
                            t.teleport_id, t.x, t.y, t.z, t.flags, p.pos[0], p.pos[1], p.pos[2]
                        ),
                    );
                    if first {
                        g.eye = (p.eye_height(), p.eye_height());
                    }
                    g.configure_player();
                    let _ = g.session.send(&play::ConfirmTeleport(t.teleport_id));
                    g.send_outgoing(reply);
                }
                Event::Time {
                    game_time,
                    day_time,
                } => g.env.set_time(game_time, day_time),
                Event::Weather { event, value } => g.env.game_event(event, value),
                Event::GameMode(m) => {
                    g.game_mode = m;
                    g.configure_player();
                }
                Event::Abilities(a) => {
                    g.abilities = Some(a);
                    g.configure_player();
                }
                Event::Attributes(attrs) => {
                    if let Some(a) = attrs
                        .iter()
                        .find(|a| a.key == "minecraft:generic.attack_speed")
                    {
                        let mods: Vec<(f64, u8)> = a
                            .modifiers
                            .iter()
                            .map(|m| (m.amount, m.operation))
                            .collect();
                        g.attack_speed = hand::attribute_value(a.base, &mods).clamp(0.0, 1024.0);
                    }
                    if let (Some(p), Some(a)) = (
                        &mut g.player,
                        attrs
                            .iter()
                            .find(|a| a.key == "minecraft:generic.movement_speed"),
                    ) {
                        p.set_movement_speed_attribute(
                            a.base,
                            a.modifiers
                                .iter()
                                .map(|m| (m.uuid, m.amount, m.operation))
                                .collect(),
                        );
                    }
                }
                Event::Velocity(v) => {
                    if let Some(p) = &mut g.player {
                        p.vel = v;
                    }
                }
                Event::CenterChunk { x, z } => g.world.set_center(x, z),
                Event::ChunkLoaded { body, .. } => {
                    if let Err(e) = g.world.load_chunk(&body) {
                        self.platform
                            .log(Level::Warn, &format!("chunk parse failed: {e}"));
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
                Event::PlayerChat {
                    chat_type,
                    sender,
                    content,
                    target,
                } => {
                    let (key, args) =
                        g.registry
                            .chat_args(chat_type, &sender, &content, target.as_deref());
                    let args: Vec<&str> = args.iter().map(String::as_str).collect();
                    g.push_chat(self.lang.format(&key, &args));
                }
                Event::Container(c) => {
                    if c.window == 0 {
                        g.inventory = c.slots;
                        g.inventory.resize(46, None);
                    }
                }
                Event::ContainerSlot(s) => {
                    if (s.window == 0 || s.window == -2) && (0..46).contains(&s.slot) {
                        g.inventory[s.slot as usize] = s.item;
                    }
                }
                Event::EntitySpawned(s) => {
                    if s.id != g.entity_id {
                        g.entities.spawn(&s);
                    }
                }
                Event::EntitiesRemoved(ids) => g.entities.remove(&ids),
                Event::EntityMoved(m) => g.entities.moved(&m),
                Event::EntityTeleported(t) => g.entities.teleported(&t),
                Event::EntityHeadTurned(h) => g.entities.head(&h),
                Event::EntityMetadata(m) => g.entities.metadata(&m),
                Event::EntityVelocity { id, velocity } => g.entities.velocity(id, velocity),
                Event::ExperienceOrbSpawned(o) => g.entities.spawn_orb(&o),
                Event::BlockEntityData(d) => g
                    .world
                    .set_block_entity_data(d.pos.x, d.pos.y, d.pos.z, d.kind, d.data),
                Event::BlockAction(a) => g.block_entities.block_action(&g.world, &a),
                Event::HeldSlot(slot) => {
                    if (0..9).contains(&slot) {
                        g.selected = slot as u8;
                        g.selected_sent = slot as u8;
                    }
                }
                Event::Health { health, food } => {
                    g.health = health;
                    g.food = food;
                    if let Some(p) = &mut g.player {
                        p.food = food;
                    }
                    // No death screen yet: respawn straight away.
                    if health <= 0.0 {
                        let _ = g.session.respawn();
                    }
                }
                Event::Disconnected { reason } => ended = Some(reason),
            }
        }
        if let Some(p) = g.pos() {
            let center = ((p[0].floor() as i32) >> 4, (p[2].floor() as i32) >> 4);
            self.view.update(&mut g.world, renderer, center);
        }
        // Vanilla leaves "Loading terrain..." once the player's chunk is present.
        if g.joined && !g.terrain_ready {
            if let Some(p) = g.pos() {
                if g.world
                    .chunk((p[0].floor() as i32) >> 4, (p[2].floor() as i32) >> 4)
                    .is_some()
                {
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
                let title = if was_joined {
                    self.tr("disconnect.lost")
                } else {
                    self.tr("connect.failed")
                };
                self.screen = Screen::Disconnected { title, reason };
            }
        }
    }
}

impl App {
    /// Run the 20 Hz client ticks this frame owes (at most 10, like vanilla) and apply the
    /// camera drag from touch, which vanilla applies every frame rather than every tick.
    fn tick_game(&mut self, dt: f32) {
        self.update_controls();
        // Vanilla releases key bindings while a screen is open and re-reads the keys' real
        // state when it closes (KeyMapping.releaseAll / setAll): movement applies only while
        // playing, from the keys as they are held.
        let playing = matches!(self.screen, Screen::Game);
        if !playing {
            self.buttons = interact::Buttons::default();
        }
        let Some(g) = &mut self.game else { return };
        if g.player.is_none() || !g.terrain_ready {
            g.tick_acc = 0.0;
            self.buttons.attack_clicks = 0;
            self.buttons.use_clicks = 0;
            return;
        }
        let m = if playing {
            self.keys.movement()
        } else {
            mc_input::Movement::default()
        };
        let input = mc_physics::Input {
            forward: m.forward,
            left: m.left,
            jump: m.jump,
            shift: m.sneak,
            sprint: m.sprint,
        };
        g.tick_acc += dt;
        let mut ticks = 0;
        while g.tick_acc >= TICK {
            g.tick_acc -= TICK;
            ticks += 1;
            if ticks > 10 {
                g.tick_acc = 0.0;
                break;
            }
            // MultiPlayerGameMode.ensureHasSentCarriedItem.
            if g.selected != g.selected_sent {
                let _ = g.session.send(&play::SSetHeldItem(g.selected as i16));
                g.selected_sent = g.selected;
            }
            let Some(p) = &mut g.player else { break };
            // Clicks happen once; held buttons count every tick (vanilla handles input before
            // ticking entities).
            let buttons = self.buttons;
            self.buttons.attack_clicks = 0;
            self.buttons.use_clicks = 0;
            self.buttons.tap = false;
            for r in g.interact.tick(buttons, g.game_mode, p, &mut g.world) {
                let r = match r {
                    interact::Request::Dig {
                        status,
                        pos,
                        face,
                        sequence,
                    } => {
                        let pos = mc_protocol::codec::BlockPos {
                            x: pos[0],
                            y: pos[1],
                            z: pos[2],
                        };
                        g.session.send(&play::PlayerAction {
                            status,
                            pos,
                            face: face as u8,
                            sequence,
                        })
                    }
                    interact::Request::UseItemOn {
                        pos,
                        face,
                        cursor,
                        inside,
                        sequence,
                    } => {
                        let pos = mc_protocol::codec::BlockPos {
                            x: pos[0],
                            y: pos[1],
                            z: pos[2],
                        };
                        g.session.send(&play::UseItemOn {
                            hand: 0,
                            pos,
                            face: face as i32,
                            cursor,
                            inside,
                            sequence,
                        })
                    }
                    interact::Request::Swing => {
                        g.hand.swing();
                        g.session.send(&play::SwingArm(0))
                    }
                    interact::Request::ResetAttackStrength => {
                        g.hand.reset_attack_strength();
                        Ok(())
                    }
                };
                if let Err(e) = r {
                    self.platform.log(Level::Warn, &format!("send failed: {e}"));
                }
            }
            let players: Vec<[f64; 3]> = std::iter::once(p.pos)
                .chain(
                    g.entities
                        .map
                        .values()
                        .filter(|e| e.kind == "player")
                        .map(|e| e.pos),
                )
                .collect();
            let flashed = g.entities.tick(&g.world, &players);
            g.block_entities.tick(&g.world, p.pos, &players);
            let held = g
                .inventory
                .get(36 + g.selected as usize)
                .and_then(Option::as_ref);
            g.hand.tick(held, p.yaw, p.pitch, g.attack_speed);
            g.env.tick();
            if flashed {
                g.env.sky_flash = 2;
            }
            g.pending_ticks += 1;
            let out = p.tick(&input, &g.world);
            // LocalPlayer.aiStep: eyes adjust to water, ten times faster in spectator mode, and
            // readjust ten ticks per tick out of it.
            let wv = &mut g.env.water_vision_time;
            if p.is_eye_in_water() {
                *wv = (*wv + if g.game_mode == 3 { 10 } else { 1 }).clamp(0, 600);
            } else if *wv > 0 {
                *wv = (*wv - 10).clamp(0, 600);
            }
            // Gui.updateVignetteBrightness.
            let dim = g
                .registry
                .dimension_render
                .get(&g.dimension_type)
                .cloned()
                .unwrap_or_default();
            let darken = env::sky_darken_levels(
                g.env.time_of_day(&dim),
                g.env.rain_level(1.0),
                g.env.thunder_level(1.0),
            );
            let at = [p.pos[0], p.pos[1] + p.eye_height() as f64, p.pos[2]];
            let dark = (1.0 - env::local_brightness(&g.world, &dim, at, darken)).clamp(0.0, 1.0);
            g.env.vignette += (dark - g.env.vignette) * 0.01;
            let eye = p.eye_height();
            g.eye.1 = g.eye.0;
            g.eye.0 += (eye - g.eye.0) * 0.5;
            for o in out {
                g.send_outgoing(o);
            }
        }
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
    let faces: Vec<_> = (0..6)
        .filter_map(|i| assets.texture(&format!("gui/title/background/panorama_{i}")))
        .collect();
    if faces.len() != 6 || faces.iter().any(|f| f.width <= 4) {
        return false;
    }
    r.set_panorama(std::array::from_fn(|i| {
        (faces[i].width, faces[i].height, faces[i].rgba.as_slice())
    }));
    true
}

fn load_options(dir: &std::path::Path) -> Vec<(String, String)> {
    std::fs::read_to_string(dir.join("options.txt"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            l.split_once(':')
                .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        })
        .collect()
}

/// How long chat lines stay visible when chat is closed (vanilla: 200 ticks).
pub(crate) const CHAT_FADE: Duration = Duration::from_secs(10);

/// The player's interpolated feet position.
fn eye_feet(p: &Player, k: f64) -> [f64; 3] {
    std::array::from_fn(|a| p.old_pos[a] + (p.pos[a] - p.old_pos[a]) * k)
}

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
