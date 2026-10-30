//! `mc-rs` — the desktop window (Windows/Linux debug build of the same app the iPad runs).
//!
//!   mc-rs [--jar PATH] [--assets DIR] [--data DIR]
//!   mc-rs --screenshot OUT.png [--size WxH] [--script "click X Y; wait MS; type TEXT; key enter"]
//!
//! Script coordinates are GUI pixels. Screenshot mode renders offscreen; no window opens.
//! Movement steps: `keydown w|a|s|d|space|shift|ctrl`, `keyup ...`, `look DX DY` (mouse
//! pixels), `face YAW PITCH` (absolute), `press|release attack|use` (mouse buttons), `log` (print the player state).
//!
//! In the window, WASD (by physical key position, so any keyboard layout works), space,
//! shift and ctrl move; the mouse is captured in game; F3 toggles the debug overlay.

use mc_app::{App, AppConfig, GameAction, GameKey, Input, Key, TouchPhase};
use mc_assets::Assets;
use mc_platform::{Level, Platform};
use mc_render::{Gpu, Renderer};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{
    DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key as WKey, KeyCode, NamedKey, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

struct Log(Instant);

impl Platform for Log {
    fn log(&self, level: Level, msg: &str) {
        if level <= Level::Info {
            eprintln!("[{:8.3}] {level:5} {msg}", self.0.elapsed().as_secs_f64());
        }
    }

    fn http(&self) -> Option<&dyn mc_platform::HttpClient> {
        Some(&Curl)
    }
}

/// HTTPS for the debug build through the system's curl (Windows 10+ and Linux have it).
struct Curl;

impl mc_platform::HttpClient for Curl {
    fn send(&self, req: &mc_platform::HttpRequest) -> Result<mc_platform::HttpResponse, String> {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mut cmd = Command::new("curl");
        cmd.args(["-sS", "-L", "--max-time", "60", "-X", req.method])
            .args(["-w", "%{stderr}%{http_code}"]);
        for (k, v) in &req.headers {
            cmd.arg("-H").arg(format!("{k}: {v}"));
        }
        if !req.body.is_empty() {
            cmd.args(["--data-binary", ""]);
        }
        let mut child = cmd
            .arg(&req.url)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("curl: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(&req.body);
        }
        let out = child.wait_with_output().map_err(|e| format!("curl: {e}"))?;
        let err = String::from_utf8_lossy(&out.stderr);
        let status: u16 = err
            .trim()
            .rsplit(|c: char| !c.is_ascii_digit())
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        if !out.status.success() || status == 0 {
            return Err(format!("{}: {}", req.url, err.trim()));
        }
        Ok(mc_platform::HttpResponse {
            status,
            body: out.stdout,
        })
    }
}

struct Args {
    jar: Option<PathBuf>,
    assets: Option<PathBuf>,
    data: PathBuf,
    screenshot: Option<PathBuf>,
    size: (u32, u32),
    script: String,
    /// Emulate a touch screen: PojavLauncher's controls, the mouse acting as one finger.
    touch: bool,
    ui_scale: f32,
    /// --game-dir: an existing Minecraft or PojavLauncher folder to take the jar, assets,
    /// control layouts and server list from.
    game_dir: Option<mc_assets::gamedir::GameDir>,
}

fn parse_args() -> Args {
    let mut a = Args {
        jar: mc_assets::default_jar_path(),
        assets: mc_assets::minecraft_dir()
            .map(|d| d.join("assets"))
            .filter(|d| d.join("indexes").exists()),
        data: default_data_dir(),
        screenshot: None,
        size: (854, 480),
        script: String::new(),
        touch: false,
        ui_scale: 1.0,
        game_dir: None,
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut it = args.into_iter();
    while let Some(k) = it.next() {
        let mut v = || {
            it.next()
                .unwrap_or_else(|| fail(&format!("{k} needs a value")))
        };
        match k.as_str() {
            "--jar" => a.jar = Some(PathBuf::from(v())),
            "--assets" => a.assets = Some(PathBuf::from(v())),
            "--no-assets" => a.assets = None,
            "--data" => a.data = PathBuf::from(v()),
            "--screenshot" => a.screenshot = Some(PathBuf::from(v())),
            "--size" => {
                let s = v();
                let (w, h) = s.split_once('x').unwrap_or_else(|| fail("--size WxH"));
                a.size = (
                    w.parse().unwrap_or_else(|_| fail("bad width")),
                    h.parse().unwrap_or_else(|_| fail("bad height")),
                );
            }
            "--script" => a.script = v(),
            "--touch" => a.touch = true,
            "--game-dir" => {
                let g = mc_assets::gamedir::scan(std::path::Path::new(&v()));
                eprintln!("{}", g.summary());
                if let Some(j) = &g.jar {
                    a.jar = Some(j.clone());
                }
                if let Some(d) = &g.assets {
                    a.assets = Some(d.clone());
                }
                a.game_dir = Some(g);
            }
            "--ui-scale" => a.ui_scale = v().parse().unwrap_or_else(|_| fail("bad --ui-scale")),
            _ => fail(&format!("unknown argument {k}")),
        }
    }
    a
}

fn fail(msg: &str) -> ! {
    eprintln!("mc-rs: {msg}");
    std::process::exit(2)
}

fn default_data_dir() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return PathBuf::from(appdata).join("mc-rs");
    }
    std::env::var_os("HOME").map_or(PathBuf::from("mc-rs-data"), |h| {
        PathBuf::from(h).join(".local/share/mc-rs")
    })
}

fn open_assets(a: &Args) -> Assets {
    let jar = a
        .jar
        .clone()
        .unwrap_or_else(|| fail("no 1.20.4 client jar found; pass --jar PATH"));
    let downloaded = a.data.join("assets");
    let dir = a
        .assets
        .clone()
        .or_else(|| downloaded.exists().then_some(downloaded));
    Assets::open(&jar, dir.as_deref()).unwrap_or_else(|e| fail(&e))
}

/// Download what is missing into the picked folder's assets, or (without a `.minecraft/assets`
/// folder) into the data folder like a launcher.
fn asset_downloads(a: &Args) -> Option<PathBuf> {
    match a.game_dir.as_ref().and_then(|g| g.assets.clone()) {
        Some(d) => Some(d),
        None => a.assets.is_none().then(|| a.data.join("assets")),
    }
}

fn main() {
    let args = parse_args();
    let platform: Arc<dyn Platform> = Arc::new(Log(Instant::now()));
    let assets = Arc::new(open_assets(&args));
    if let Some(out) = args.screenshot.clone() {
        screenshot(&args, assets, platform, &out);
        return;
    }
    let event_loop = EventLoop::new().unwrap_or_else(|e| fail(&format!("event loop: {e}")));
    let mut gui = Gui {
        args,
        assets,
        platform,
        state: None,
    };
    event_loop
        .run_app(&mut gui)
        .unwrap_or_else(|e| fail(&format!("{e}")));
}

/// Parse and run one script step against the app. Returns how long to keep rendering frames.
fn run_step(app: &mut App, step: &str, scale: f32) -> Duration {
    let parts: Vec<&str> = step.split_whitespace().collect();
    match parts.as_slice() {
        ["click", x, y] => {
            let (x, y): (f32, f32) = (x.parse().unwrap_or(0.0), y.parse().unwrap_or(0.0));
            app.input(Input::PointerMove {
                x: x * scale,
                y: y * scale,
            });
            app.input(Input::PointerDown {
                x: x * scale,
                y: y * scale,
            });
            app.input(Input::PointerUp {
                x: x * scale,
                y: y * scale,
            });
        }
        ["move", x, y] => {
            let (x, y): (f32, f32) = (x.parse().unwrap_or(0.0), y.parse().unwrap_or(0.0));
            app.input(Input::PointerMove {
                x: x * scale,
                y: y * scale,
            });
        }
        ["drag", x1, y1, x2, y2] => {
            let p = |v: &str| v.parse::<f32>().unwrap_or(0.0) * scale;
            app.input(Input::PointerDown { x: p(x1), y: p(y1) });
            app.input(Input::PointerMove { x: p(x2), y: p(y2) });
            app.input(Input::PointerUp { x: p(x2), y: p(y2) });
        }
        ["wait", ms] => return Duration::from_millis(ms.parse().unwrap_or(0)),
        // Fingers, in physical pixels: tdown/tmove/tup ID X Y.
        [t @ ("tdown" | "tmove" | "tup"), id, x, y] => {
            let phase = match *t {
                "tdown" => TouchPhase::Began,
                "tmove" => TouchPhase::Moved,
                _ => TouchPhase::Ended,
            };
            app.input(Input::Touch {
                id: id.parse().unwrap_or(0),
                phase,
                x: x.parse().unwrap_or(0.0),
                y: y.parse().unwrap_or(0.0),
            });
        }
        ["keydown" | "keyup", k] => {
            let key = game_key_named(k).unwrap_or_else(|| fail(&format!("unknown game key {k}")));
            app.input(Input::GameKey {
                key,
                down: parts[0] == "keydown",
            });
        }
        ["press" | "release", b @ ("attack" | "use")] => app.input(Input::MouseButton {
            right: *b == "use",
            down: parts[0] == "press",
        }),
        ["face", yaw, pitch] => {
            app.set_rotation(yaw.parse().unwrap_or(0.0), pitch.parse().unwrap_or(0.0))
        }
        ["look", dx, dy] => app.input(Input::MouseLook {
            dx: dx.parse().unwrap_or(0.0),
            dy: dy.parse().unwrap_or(0.0),
        }),
        ["log"] => eprintln!(
            "{}",
            app.debug_player().unwrap_or_else(|| "no player".into())
        ),
        ["type", ..] => app.input(Input::Text(step.trim_start()[4..].trim_start().to_owned())),
        ["key", k] => {
            let key = match *k {
                "enter" => Key::Enter,
                "escape" => Key::Escape,
                "backspace" => Key::Backspace,
                "tab" => Key::Tab,
                "up" => Key::Up,
                "down" => Key::Down,
                "chat" => Key::Chat,
                "f3" => Key::Debug,
                n if n.len() == 1 && ("1"..="9").contains(&n) => {
                    Key::Hotbar(n.parse::<u8>().unwrap() - 1)
                }
                other => fail(&format!("unknown key {other}")),
            };
            app.input(Input::Key(key));
        }
        [] => {}
        _ => fail(&format!("bad script step: {step}")),
    }
    Duration::ZERO
}

fn screenshot(args: &Args, assets: Arc<Assets>, platform: Arc<dyn Platform>, out: &PathBuf) {
    let gpu = Arc::new(Gpu::new(Gpu::default_instance(), None).unwrap_or_else(|e| fail(&e)));
    platform.log(Level::Info, &format!("GPU: {}", gpu.adapter_name()));
    let mut renderer = Renderer::new(gpu, wgpu::TextureFormat::Rgba8Unorm);
    let cfg = AppConfig {
        data_dir: args.data.clone(),
        allow_quit: true,
        touch: args.touch,
        ui_scale: args.ui_scale,
        asset_downloads: asset_downloads(args),
        game_dir: args.game_dir.clone(),
    };
    let mut app =
        App::new(assets.clone(), &mut renderer, platform.clone(), cfg).unwrap_or_else(|e| fail(&e));
    let (w, h) = args.size;
    let scale = mc_app::gui_scale(w, h) as f32;
    // Every frame is rendered offscreen, as in the window, so GPU statistics and timings are real.
    let target = renderer
        .gpu
        .device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("screenshot frames"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: renderer.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
    let view = target.create_view(&Default::default());
    // Per frame: total, then app update, render encoding/submission and waiting for the GPU.
    let mut frame_times: Vec<[Duration; 4]> = Vec::new();
    let mut step_frame = |app: &mut App, renderer: &mut Renderer| {
        let t = Instant::now();
        let list = app.frame(renderer, w, h);
        let t1 = Instant::now();
        renderer.render(&list, &view, w, h);
        let t2 = Instant::now();
        renderer.gpu.device.poll(wgpu::Maintain::Wait);
        frame_times.push([t.elapsed(), t1 - t, t2 - t1, t2.elapsed()]);
    };
    // First frame establishes the GUI size for hit-testing.
    step_frame(&mut app, &mut renderer);
    for step in args.script.split(';') {
        let wait = run_step(&mut app, step.trim(), scale);
        let until = Instant::now() + wait;
        loop {
            step_frame(&mut app, &mut renderer);
            if Instant::now() >= until {
                break;
            }
            std::thread::sleep(Duration::from_millis(16));
        }
    }
    let tail: Vec<[f64; 4]> = frame_times
        .iter()
        .rev()
        .take(60)
        .map(|d| d.map(|d| d.as_secs_f64() * 1000.0))
        .collect();
    if !tail.is_empty() {
        let avg = |k: usize| tail.iter().map(|t| t[k]).sum::<f64>() / tail.len() as f64;
        let max = tail.iter().map(|t| t[0]).fold(0.0, f64::max);
        platform.log(
            Level::Info,
            &format!(
                "last {} frames: avg {:.2} ms, max {max:.2} ms (CPU+GPU, synchronous; app {:.2}, encode {:.2}, GPU wait {:.2})",
                tail.len(),
                avg(0),
                avg(1),
                avg(2),
                avg(3)
            ),
        );
    }
    let ws = renderer.world_stats();
    platform.log(
        Level::Info,
        &format!(
            "world: {} sections, {} drawn, {} quads drawn, {:.1} MiB mesh data in {:.1} MiB of GPU buffers",
            ws.sections,
            ws.drawn_sections,
            ws.drawn_quads,
            ws.gpu_bytes as f64 / 1048576.0,
            ws.gpu_capacity as f64 / 1048576.0
        ),
    );
    let t = Instant::now();
    let list = app.frame(&mut renderer, w, h);
    let rgba = renderer.render_to_rgba(&list, w, h);
    platform.log(
        Level::Info,
        &format!(
            "rendered {w}x{h} in {:.1} ms ({} vertices)",
            t.elapsed().as_secs_f64() * 1000.0,
            list.verts.len()
        ),
    );
    let img = mc_assets::Image {
        width: w,
        height: h,
        rgba,
    };
    std::fs::write(out, mc_assets::png::encode(&img))
        .unwrap_or_else(|e| fail(&format!("{}: {e}", out.display())));
    platform.log(Level::Info, &format!("wrote {}", out.display()));
}

struct State {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    app: App,
    cursor: PhysicalPosition<f64>,
    /// The cursor is captured for mouse look.
    grabbed: bool,
    /// --touch: the left button is down, acting as a finger.
    finger: bool,
    /// Ctrl is held (Ctrl+Q drops the stack).
    ctrl: bool,
    frames: u32,
    fps_since: Instant,
}

struct Gui {
    args: Args,
    assets: Arc<Assets>,
    platform: Arc<dyn Platform>,
    state: Option<State>,
}

impl ApplicationHandler for Gui {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("mc-rs")
            .with_inner_size(LogicalSize::new(854.0, 480.0));
        let window = Arc::new(
            el.create_window(attrs)
                .unwrap_or_else(|e| fail(&format!("window: {e}"))),
        );
        let instance = Gpu::default_instance();
        let surface = instance
            .create_surface(window.clone())
            .unwrap_or_else(|e| fail(&format!("surface: {e}")));
        let gpu = Arc::new(Gpu::new(instance, Some(&surface)).unwrap_or_else(|e| fail(&e)));
        self.platform
            .log(Level::Info, &format!("GPU: {}", gpu.adapter_name()));
        let caps = surface.get_capabilities(&gpu.adapter);
        let format = mc_render::pick_format(&caps);
        let size = window.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 2,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
        };
        surface.configure(&gpu.device, &config);
        let mut renderer = Renderer::new(gpu, format);
        let cfg = AppConfig {
            data_dir: self.args.data.clone(),
            allow_quit: true,
            touch: self.args.touch,
            ui_scale: self.args.ui_scale,
            asset_downloads: asset_downloads(&self.args),
            game_dir: self.args.game_dir.clone(),
        };
        let app = App::new(
            self.assets.clone(),
            &mut renderer,
            self.platform.clone(),
            cfg,
        )
        .unwrap_or_else(|e| fail(&e));
        self.state = Some(State {
            window,
            surface,
            config,
            renderer,
            app,
            cursor: PhysicalPosition::new(0.0, 0.0),
            grabbed: false,
            finger: false,
            ctrl: false,
            frames: 0,
            fps_since: Instant::now(),
        });
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(s) = &mut self.state else { return };
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(size) => {
                s.config.width = size.width.max(1);
                s.config.height = size.height.max(1);
                s.surface.configure(&s.renderer.gpu.device, &s.config);
            }
            WindowEvent::CursorMoved { position, .. } if self.args.touch => {
                s.cursor = position;
                if s.finger {
                    s.app.input(Input::Touch {
                        id: 1,
                        phase: TouchPhase::Moved,
                        x: position.x as f32,
                        y: position.y as f32,
                    });
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } if self.args.touch => {
                s.finger = state == ElementState::Pressed;
                s.app.input(Input::Touch {
                    id: 1,
                    phase: if s.finger {
                        TouchPhase::Began
                    } else {
                        TouchPhase::Ended
                    },
                    x: s.cursor.x as f32,
                    y: s.cursor.y as f32,
                });
            }
            WindowEvent::CursorMoved { position, .. } => {
                s.cursor = position;
                s.app.input(Input::PointerMove {
                    x: position.x as f32,
                    y: position.y as f32,
                });
            }
            WindowEvent::CursorLeft { .. } => s.app.input(Input::PointerLeave),
            WindowEvent::MouseInput {
                state,
                button: button @ (MouseButton::Left | MouseButton::Right),
                ..
            } if s.grabbed => {
                s.app.input(Input::MouseButton {
                    right: button == MouseButton::Right,
                    down: state == ElementState::Pressed,
                });
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Middle,
                ..
            } if s.grabbed => s.app.input(Input::Action(GameAction::PickBlock)),
            WindowEvent::MouseInput {
                state,
                button: button @ (MouseButton::Right | MouseButton::Middle),
                ..
            } => {
                let (x, y) = (s.cursor.x as f32, s.cursor.y as f32);
                let button = if button == MouseButton::Right { 1 } else { 2 };
                s.app.input(if state == ElementState::Pressed {
                    Input::PointerButton { x, y, button }
                } else {
                    Input::PointerRelease { x, y, button }
                });
            }
            WindowEvent::KeyboardInput { event, .. }
                if !s.app.wants_text_input()
                    && event.physical_key == PhysicalKey::Code(KeyCode::Tab) =>
            {
                s.app
                    .input(Input::PlayerList(event.state == ElementState::Pressed));
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && !s.app.wants_text_input()
                    && matches!(event.physical_key, PhysicalKey::Code(c) if action_key(c).is_some()) =>
            {
                if let PhysicalKey::Code(c) = event.physical_key {
                    if let Some(mut a) = action_key(c) {
                        if a == GameAction::Drop && s.ctrl {
                            a = GameAction::DropStack;
                        }
                        s.app.input(Input::Action(a));
                    }
                }
            }
            WindowEvent::ModifiersChanged(m) => s.ctrl = m.state().control_key(),
            WindowEvent::Focused(false) => {
                for k in [
                    GameKey::Forward,
                    GameKey::Back,
                    GameKey::Left,
                    GameKey::Right,
                    GameKey::Jump,
                    GameKey::Sneak,
                    GameKey::Sprint,
                ] {
                    s.app.input(Input::GameKey {
                        key: k,
                        down: false,
                    });
                }
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && !s.app.wants_text_input()
                    && matches!(event.physical_key, PhysicalKey::Code(c) if hotbar_key(c).is_some()) =>
            {
                if let PhysicalKey::Code(c) = event.physical_key {
                    if let Some(n) = hotbar_key(c) {
                        s.app.input(Input::Key(Key::Hotbar(n)));
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. }
                if !s.app.wants_text_input()
                    && matches!(event.physical_key, PhysicalKey::Code(c) if game_key_code(c).is_some()) =>
            {
                if let PhysicalKey::Code(c) = event.physical_key {
                    if let Some(key) = game_key_code(c) {
                        s.app.input(Input::GameKey {
                            key,
                            down: event.state == ElementState::Pressed,
                        });
                    }
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                s.app.input(Input::PointerDown {
                    x: s.cursor.x as f32,
                    y: s.cursor.y as f32,
                });
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                s.app.input(Input::PointerUp {
                    x: s.cursor.x as f32,
                    y: s.cursor.y as f32,
                });
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 20.0,
                };
                s.app.input(Input::Scroll { lines });
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let named = match &event.logical_key {
                    WKey::Named(NamedKey::Backspace) => Some(Key::Backspace),
                    WKey::Named(NamedKey::Delete) => Some(Key::Delete),
                    WKey::Named(NamedKey::Enter) => Some(Key::Enter),
                    WKey::Named(NamedKey::Escape) => Some(Key::Escape),
                    WKey::Named(NamedKey::Tab) => Some(Key::Tab),
                    WKey::Named(NamedKey::ArrowLeft) => Some(Key::Left),
                    WKey::Named(NamedKey::ArrowRight) => Some(Key::Right),
                    WKey::Named(NamedKey::ArrowUp) => Some(Key::Up),
                    WKey::Named(NamedKey::ArrowDown) => Some(Key::Down),
                    WKey::Named(NamedKey::Home) => Some(Key::Home),
                    WKey::Named(NamedKey::End) => Some(Key::End),
                    WKey::Named(NamedKey::F3) => Some(Key::Debug),
                    _ => None,
                };
                if let Some(k) = named {
                    s.app.input(Input::Key(k));
                } else if let Some(text) = event
                    .text
                    .as_ref()
                    .filter(|t| !t.chars().any(char::is_control))
                {
                    if !s.app.wants_text_input() && text.eq_ignore_ascii_case("t") {
                        s.app.input(Input::Key(Key::Chat));
                    } else {
                        s.app.input(Input::Text(text.to_string()));
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                let frame = match s.surface.get_current_texture() {
                    Ok(f) => f,
                    Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                        s.surface.configure(&s.renderer.gpu.device, &s.config);
                        return;
                    }
                    Err(e) => {
                        self.platform.log(Level::Warn, &format!("surface: {e}"));
                        return;
                    }
                };
                let view = frame.texture.create_view(&Default::default());
                let (w, h) = (s.config.width, s.config.height);
                let list = s.app.frame(&mut s.renderer, w, h);
                s.renderer.render(&list, &view, w, h);
                frame.present();
                s.frames += 1;
                if s.fps_since.elapsed() >= Duration::from_secs(1) {
                    s.window.set_title(&format!("mc-rs — {} fps", s.frames));
                    s.frames = 0;
                    s.fps_since = Instant::now();
                }
                if s.app.wants_quit() {
                    el.exit();
                }
                let grab = s.app.wants_mouse_grab() && s.window.has_focus();
                if grab != s.grabbed {
                    s.grabbed = grab;
                    if grab {
                        // Locked is not available on Windows; confining and reading raw motion works.
                        let _ = s
                            .window
                            .set_cursor_grab(CursorGrabMode::Locked)
                            .or_else(|_| s.window.set_cursor_grab(CursorGrabMode::Confined));
                    } else {
                        let _ = s.window.set_cursor_grab(CursorGrabMode::None);
                    }
                    s.window.set_cursor_visible(!grab);
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _el: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        if let (Some(s), DeviceEvent::MouseMotion { delta }) = (&mut self.state, event) {
            if s.grabbed {
                s.app.input(Input::MouseLook {
                    dx: delta.0 as f32,
                    dy: delta.1 as f32,
                });
            }
        }
    }

    fn about_to_wait(&mut self, _el: &ActiveEventLoop) {
        if let Some(s) = &self.state {
            s.window.request_redraw();
        }
    }
}

fn game_key_named(k: &str) -> Option<GameKey> {
    Some(match k {
        "w" => GameKey::Forward,
        "s" => GameKey::Back,
        "a" => GameKey::Left,
        "d" => GameKey::Right,
        "space" => GameKey::Jump,
        "shift" => GameKey::Sneak,
        "ctrl" => GameKey::Sprint,
        _ => return None,
    })
}

/// Vanilla's default movement keys, by physical position.
fn game_key_code(code: KeyCode) -> Option<GameKey> {
    Some(match code {
        KeyCode::KeyW => GameKey::Forward,
        KeyCode::KeyS => GameKey::Back,
        KeyCode::KeyA => GameKey::Left,
        KeyCode::KeyD => GameKey::Right,
        KeyCode::Space => GameKey::Jump,
        KeyCode::ShiftLeft => GameKey::Sneak,
        KeyCode::ControlLeft => GameKey::Sprint,
        _ => return None,
    })
}

/// Number keys 1-9 select hotbar slots 0-8.
fn hotbar_key(code: KeyCode) -> Option<u8> {
    let keys = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
    ];
    keys.iter().position(|k| *k == code).map(|i| i as u8)
}

/// Key bindings beyond movement: E inventory, Q drop, F swap hands, F5 camera.
fn action_key(code: KeyCode) -> Option<GameAction> {
    Some(match code {
        KeyCode::KeyE => GameAction::Inventory,
        KeyCode::KeyQ => GameAction::Drop,
        KeyCode::KeyF => GameAction::SwapHands,
        KeyCode::F5 => GameAction::CameraType,
        _ => return None,
    })
}
