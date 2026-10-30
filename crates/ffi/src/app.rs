//! C ABI for the full app on iOS: the shell owns a `CAMetalLayer`, a display link, touches and
//! the keyboard; everything else runs here. Header: `ios/mcclient.h`.

use mc_app::{App, AppConfig, GameAction, GameKey, Input, Key, TouchPhase};
use mc_assets::gamedir::GameDir;
use mc_assets::Assets;
use mc_platform::{Level, Platform};
use mc_render::{Gpu, Renderer};
use std::ffi::{c_char, c_void, CStr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Logs to stderr (device console) and to `Documents/mc-rs-log.txt`, which the user can open in
/// Files or share from the launcher: the only way to see what happened without a Mac.
struct FileLog {
    file: Mutex<Option<std::fs::File>>,
    start: std::time::Instant,
}

impl FileLog {
    fn new(docs: &Path) -> FileLog {
        let file = std::fs::File::create(docs.join(LOG_NAME)).ok();
        FileLog {
            file: Mutex::new(file),
            start: std::time::Instant::now(),
        }
    }

    #[cfg(target_os = "ios")]
    fn http(&self) -> Option<&dyn mc_platform::HttpClient> {
        Some(&ShellHttp)
    }
}

/// HTTPS through the shell's NSURLSession (`mcc_shell_http` in ios/main.m).
#[cfg(target_os = "ios")]
struct ShellHttp;

#[cfg(target_os = "ios")]
extern "C" {
    fn mcc_shell_http(
        method: *const c_char,
        url: *const c_char,
        headers: *const c_char,
        body: *const u8,
        body_len: usize,
        ctx: *mut c_void,
        sink: unsafe extern "C" fn(*mut c_void, *const u8, usize),
    ) -> i32;
}

#[cfg(target_os = "ios")]
unsafe extern "C" fn http_sink(ctx: *mut c_void, data: *const u8, len: usize) {
    let out = &mut *(ctx as *mut Vec<u8>);
    if !data.is_null() {
        out.extend_from_slice(std::slice::from_raw_parts(data, len));
    }
}

#[cfg(target_os = "ios")]
impl mc_platform::HttpClient for ShellHttp {
    fn send(&self, req: &mc_platform::HttpRequest) -> Result<mc_platform::HttpResponse, String> {
        use std::ffi::CString;
        let method = CString::new(req.method).map_err(|e| e.to_string())?;
        let url = CString::new(req.url.as_str()).map_err(|e| e.to_string())?;
        let headers: String = req
            .headers
            .iter()
            .map(|(k, v)| {
                format!(
                    "{k}: {v}
"
                )
            })
            .collect();
        let headers = CString::new(headers).map_err(|e| e.to_string())?;
        let mut body = Vec::new();
        // SAFETY: the C strings and buffers live across the blocking call; the sink only
        // appends to `body`.
        let status = unsafe {
            mcc_shell_http(
                method.as_ptr(),
                url.as_ptr(),
                headers.as_ptr(),
                req.body.as_ptr(),
                req.body.len(),
                &mut body as *mut Vec<u8> as *mut c_void,
                http_sink,
            )
        };
        if status < 0 {
            return Err(format!("{}: {}", req.url, String::from_utf8_lossy(&body)));
        }
        Ok(mc_platform::HttpResponse {
            status: status as u16,
            body,
        })
    }
}

const LOG_NAME: &str = "mc-rs-log.txt";
/// Stop writing after this much so a runaway loop can't fill the device.
const LOG_LIMIT: u64 = 4 << 20;

impl Platform for FileLog {
    fn log(&self, level: Level, msg: &str) {
        if level > Level::Info {
            return;
        }
        let line = format!(
            "[{:9.3}] {level:5} {msg}\n",
            self.start.elapsed().as_secs_f64()
        );
        eprint!("mc-rs {line}");
        let mut f = self.file.lock().unwrap();
        if let Some(file) = f.as_mut() {
            use std::io::Write;
            let too_big = file.metadata().map_or(true, |m| m.len() > LOG_LIMIT);
            if too_big || file.write_all(line.as_bytes()).is_err() {
                *f = None;
            }
        }
    }
}

pub struct McApp {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    app: App,
    platform: Arc<dyn Platform>,
    frames: u64,
    surface_errors: u64,
}

/// The jar and assets to use: the picked game folder's when it has a 1.20.4 jar, else a jar
/// copied into `dir`. Assets come from the game folder when it has them.
fn find_game(dir: &Path, game: Option<&GameDir>) -> Result<(PathBuf, Assets), String> {
    let assets = game
        .and_then(|g| g.assets.clone())
        .or_else(|| Some(dir.join("assets")).filter(|a| a.exists()));
    if let Some(j) = game.and_then(|g| g.jar.as_ref()) {
        match Assets::open(j, assets.as_deref()) {
            Ok(a) => return Ok((j.clone(), a)),
            Err(e) => return Err(format!("{}: {e}", j.display())),
        }
    }
    let (jar, _) = find_jar(dir)?;
    let a = Assets::open(&jar, assets.as_deref()).map_err(|e| format!("{}: {e}", jar.display()))?;
    Ok((jar, a))
}

/// Find the user's client jar in `dir`: prefer names containing "1.20.4", accept any valid jar.
fn find_jar(dir: &Path) -> Result<(PathBuf, Assets), String> {
    let mut jars: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("jar")))
        .collect();
    jars.sort_by_key(|p| !p.to_string_lossy().contains("1.20.4"));
    let assets_dir = dir.join("assets");
    let mut last_err = "No .jar file found. Copy your Minecraft 1.20.4 client jar (versions/1.20.4/1.20.4.jar) here.".to_owned();
    for j in jars {
        match Assets::open(&j, assets_dir.exists().then_some(assets_dir.as_path())) {
            Ok(a) => return Ok((j, a)),
            Err(e) => last_err = format!("{}: {e}", j.display()),
        }
    }
    Err(last_err)
}

unsafe fn write_err(msg: &str, buf: *mut c_char, cap: usize) {
    if buf.is_null() || cap == 0 {
        return;
    }
    let n = msg.len().min(cap - 1);
    std::ptr::copy_nonoverlapping(msg.as_ptr(), buf as *mut u8, n);
    *buf.add(n) = 0;
}

/// Create the app on a `CAMetalLayer`. On failure returns NULL and writes a message to `err`.
///
/// # Safety
/// `metal_layer` must be a valid `CAMetalLayer*` that outlives the app; `documents_dir` a C
/// string; `err` writable for `err_cap` bytes. Call from the main thread.
#[no_mangle]
pub unsafe extern "C" fn mcc_app_create(
    metal_layer: *mut c_void,
    width: u32,
    height: u32,
    documents_dir: *const c_char,
    game_dir: *const c_char,
    err: *mut c_char,
    err_cap: usize,
) -> *mut McApp {
    let result = (|| -> Result<McApp, String> {
        if documents_dir.is_null() || metal_layer.is_null() {
            return Err("null argument".into());
        }
        let docs = PathBuf::from(
            CStr::from_ptr(documents_dir)
                .to_str()
                .map_err(|_| "documents path is not UTF-8")?,
        );
        let platform: Arc<dyn Platform> = Arc::new(FileLog::new(&docs));
        platform.log(
            Level::Info,
            &format!("mc-rs starting; drawable {width}x{height}"),
        );
        let game = (!game_dir.is_null())
            .then(|| CStr::from_ptr(game_dir).to_str().ok())
            .flatten()
            .map(|p| mc_assets::gamedir::scan(Path::new(p)));
        if let Some(g) = &game {
            platform.log(
                Level::Info,
                &format!(
                    "game folder {}:
{}",
                    g.root.display(),
                    g.summary()
                ),
            );
        }
        let (jar, assets) =
            find_game(&docs, game.as_ref()).inspect_err(|e| platform.log(Level::Error, e))?;
        platform.log(Level::Info, &format!("using jar {}", jar.display()));
        let instance = Gpu::default_instance();
        let surface = create_layer_surface(&instance, metal_layer)?;
        let gpu = Arc::new(Gpu::new(instance, Some(&surface))?);
        platform.log(Level::Info, &format!("GPU: {}", gpu.adapter_name()));
        let caps = surface.get_capabilities(&gpu.adapter);
        let format = mc_render::pick_format(&caps);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: width.max(1),
            height: height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
        };
        surface.configure(&gpu.device, &config);
        let mut renderer = Renderer::new(gpu, format);
        let cfg = AppConfig {
            asset_downloads: Some(
                game.as_ref()
                    .and_then(|g| g.assets.clone())
                    .unwrap_or_else(|| docs.join("assets")),
            ),
            game_dir: game,
            data_dir: docs,
            allow_quit: false,
            touch: true,
            ui_scale: 2.0,
        };
        let app = App::new(Arc::new(assets), &mut renderer, platform.clone(), cfg)?;
        Ok(McApp {
            surface,
            config,
            renderer,
            app,
            platform,
            frames: 0,
            surface_errors: 0,
        })
    })();
    match result {
        Ok(a) => Box::into_raw(Box::new(a)),
        Err(e) => {
            write_err(&e, err, err_cap);
            std::ptr::null_mut()
        }
    }
}

#[cfg(any(target_os = "ios", target_os = "macos"))]
unsafe fn create_layer_surface(
    instance: &wgpu::Instance,
    layer: *mut c_void,
) -> Result<wgpu::Surface<'static>, String> {
    instance
        .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(layer))
        .map_err(|e| format!("surface: {e}"))
}

#[cfg(not(any(target_os = "ios", target_os = "macos")))]
unsafe fn create_layer_surface(
    _: &wgpu::Instance,
    _: *mut c_void,
) -> Result<wgpu::Surface<'static>, String> {
    Err("CAMetalLayer surfaces exist only on Apple platforms".into())
}

/// # Safety
/// `a` must come from `mcc_app_create`.
#[no_mangle]
pub unsafe extern "C" fn mcc_app_resize(a: *mut McApp, width: u32, height: u32) {
    let Some(a) = a.as_mut() else { return };
    let (w, h) = (width.max(1), height.max(1));
    // UIKit lays out often (keyboard, rotation); only reconfigure on a real size change.
    if (w, h) == (a.config.width, a.config.height) {
        return;
    }
    a.platform.log(
        Level::Info,
        &format!("resize {}x{} -> {w}x{h}", a.config.width, a.config.height),
    );
    a.config.width = w;
    a.config.height = h;
    a.surface.configure(&a.renderer.gpu.device, &a.config);
}

/// Render one frame. Call from the display link.
///
/// # Safety
/// `a` must come from `mcc_app_create`.
#[no_mangle]
pub unsafe extern "C" fn mcc_app_frame(a: *mut McApp) {
    let Some(a) = a.as_mut() else { return };
    a.frames += 1;
    let (w, h) = (a.config.width, a.config.height);
    // Always advance the app, even if this frame can't be shown, so input and network
    // keep being processed.
    let list = a.app.frame(&mut a.renderer, w, h);
    match a.surface.get_current_texture() {
        Ok(frame) => {
            let view = frame.texture.create_view(&Default::default());
            a.renderer.render(&list, &view, w, h);
            frame.present();
        }
        Err(e) => {
            a.surface_errors += 1;
            if a.surface_errors <= 10 || a.surface_errors % 600 == 0 {
                a.platform.log(
                    Level::Warn,
                    &format!(
                        "surface error #{} at frame {}: {e:?}",
                        a.surface_errors, a.frames
                    ),
                );
            }
            if matches!(e, wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) {
                a.surface.configure(&a.renderer.gpu.device, &a.config);
            }
        }
    }
    if a.frames % 600 == 0 {
        a.platform.log(
            Level::Info,
            &format!(
                "heartbeat: {} frames, {} surface errors, {w}x{h}",
                a.frames, a.surface_errors
            ),
        );
    }
}

/// One finger, in drawable pixels. `id` identifies the finger from began to ended (several can
/// be down at once). phase: 0 began, 1 moved, 2 ended, 3 cancelled.
///
/// # Safety
/// `a` must come from `mcc_app_create`.
#[no_mangle]
pub unsafe extern "C" fn mcc_app_touch(a: *mut McApp, id: u64, phase: i32, x: f32, y: f32) {
    let Some(a) = a.as_mut() else { return };
    let phase = match phase {
        0 => TouchPhase::Began,
        1 => TouchPhase::Moved,
        2 => TouchPhase::Ended,
        _ => TouchPhase::Cancelled,
    };
    a.app.input(Input::Touch { id, phase, x, y });
}

/// Movement key from a hardware keyboard: 0 forward, 1 back, 2 left, 3 right, 4 jump, 5 sneak,
/// 6 sprint.
///
/// # Safety
/// `a` must come from `mcc_app_create`.
#[no_mangle]
pub unsafe extern "C" fn mcc_app_game_key(a: *mut McApp, key: i32, down: bool) {
    let Some(a) = a.as_mut() else { return };
    let key = match key {
        0 => GameKey::Forward,
        1 => GameKey::Back,
        2 => GameKey::Left,
        3 => GameKey::Right,
        4 => GameKey::Jump,
        5 => GameKey::Sneak,
        6 => GameKey::Sprint,
        _ => return,
    };
    a.app.input(Input::GameKey { key, down });
}

/// Typed text (UTF-8) from the keyboard.
///
/// # Safety
/// `a` must come from `mcc_app_create`; `text` must be a C string.
#[no_mangle]
pub unsafe extern "C" fn mcc_app_text(a: *mut McApp, text: *const c_char) {
    let (Some(a), false) = (a.as_mut(), text.is_null()) else {
        return;
    };
    if let Ok(s) = CStr::from_ptr(text).to_str() {
        a.app.input(Input::Text(s.to_owned()));
    }
}

/// Special keys: 0 backspace, 1 enter, 2 escape, 3 tab, 4 up, 5 down, 6 left, 7 right.
///
/// # Safety
/// `a` must come from `mcc_app_create`.
#[no_mangle]
pub unsafe extern "C" fn mcc_app_key(a: *mut McApp, key: i32) {
    let Some(a) = a.as_mut() else { return };
    let k = match key {
        0 => Key::Backspace,
        1 => Key::Enter,
        2 => Key::Escape,
        3 => Key::Tab,
        4 => Key::Up,
        5 => Key::Down,
        6 => Key::Left,
        7 => Key::Right,
        _ => return,
    };
    a.app.input(Input::Key(k));
}

/// Whether a text field has focus (show the on-screen keyboard).
///
/// # Safety
/// `a` must come from `mcc_app_create`.
#[no_mangle]
pub unsafe extern "C" fn mcc_app_wants_keyboard(a: *const McApp) -> bool {
    a.as_ref().is_some_and(|a| a.app.wants_text_input())
}

/// The user dismissed the on-screen keyboard: text fields lose focus.
///
/// # Safety
/// `a` must come from `mcc_app_create`.
#[no_mangle]
pub unsafe extern "C" fn mcc_app_keyboard_hidden(a: *mut McApp) {
    if let Some(a) = a.as_mut() {
        a.app.keyboard_dismissed();
    }
}

/// Scan a folder the user picked for an existing installation; writes a summary for the
/// launcher into `buf` and returns whether it has a 1.20.4 jar.
///
/// # Safety
/// `path` must be a C string; `buf` writable for `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn mcc_scan_game_dir(
    path: *const c_char,
    buf: *mut c_char,
    cap: usize,
) -> bool {
    if path.is_null() {
        return false;
    }
    let Ok(p) = CStr::from_ptr(path).to_str() else {
        return false;
    };
    let g = mc_assets::gamedir::scan(Path::new(p));
    write_err(&g.summary(), buf, cap);
    g.jar.is_some()
}

/// A game controller button: GLFW gamepad numbering (A 0, B 1, X 2, Y 3, bumpers 4/5,
/// back 6, start 7, guide 8, stick clicks 9/10, d-pad 11-14), triggers 349/350.
///
/// # Safety
/// `a` must come from `mcc_app_create`.
#[no_mangle]
pub unsafe extern "C" fn mcc_app_gamepad_button(a: *mut McApp, button: i32, pressed: bool) {
    if let Some(a) = a.as_mut() {
        a.app.gamepad_button(button, pressed);
    }
}

/// A game controller thumbstick, axes -1..1 with y up.
///
/// # Safety
/// `a` must come from `mcc_app_create`.
#[no_mangle]
pub unsafe extern "C" fn mcc_app_gamepad_stick(a: *mut McApp, left: bool, x: f32, y: f32) {
    if let Some(a) = a.as_mut() {
        a.app.gamepad_stick(left, x, y);
    }
}

/// Physical pixels per point (`UIScreen.nativeScale`), for the touch controls' layout.
///
/// # Safety
/// `a` must come from `mcc_app_create`.
#[no_mangle]
pub unsafe extern "C" fn mcc_app_set_ui_scale(a: *mut McApp, scale: f32) {
    if let Some(a) = a.as_mut() {
        a.app.set_ui_scale(scale);
    }
}

/// Haptic taps the controls asked for since the last call: bit 0 light, bit 1 medium.
///
/// # Safety
/// `a` must come from `mcc_app_create`.
#[no_mangle]
pub unsafe extern "C" fn mcc_app_take_haptics(a: *mut McApp) -> u8 {
    a.as_mut().map_or(0, |a| a.app.take_haptics())
}

/// Key bindings from a hardware keyboard: 0 inventory, 1 camera type, 2 drop, 3 drop stack,
/// 4 swap hands, 5 pick block.
///
/// # Safety
/// `a` must come from `mcc_app_create`.
#[no_mangle]
pub unsafe extern "C" fn mcc_app_action(a: *mut McApp, action: i32) {
    let Some(a) = a.as_mut() else { return };
    let action = match action {
        0 => GameAction::Inventory,
        1 => GameAction::CameraType,
        2 => GameAction::Drop,
        3 => GameAction::DropStack,
        4 => GameAction::SwapHands,
        5 => GameAction::PickBlock,
        _ => return,
    };
    a.app.input(Input::Action(action));
}

/// The player list key (Tab) held or released.
///
/// # Safety
/// `a` must come from `mcc_app_create`.
#[no_mangle]
pub unsafe extern "C" fn mcc_app_player_list(a: *mut McApp, down: bool) {
    if let Some(a) = a.as_mut() {
        a.app.input(Input::PlayerList(down));
    }
}

/// # Safety
/// `a` must come from `mcc_app_create` and not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn mcc_app_free(a: *mut McApp) {
    if !a.is_null() {
        drop(Box::from_raw(a));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_jar_message() {
        let dir = std::env::temp_dir().join(format!("mcrs-ffi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let e = find_jar(&dir).err().unwrap();
        assert!(e.contains("1.20.4"), "{e}");
        std::fs::remove_dir_all(&dir).ok();
    }
}
