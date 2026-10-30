//! Touch devices: PojavLauncher's on-screen controls (`mc_input::pojav`) feed the same key and
//! mouse handling as a desktop keyboard and mouse, and are drawn over the game like Pojav's
//! UIKit buttons. A game controller goes through Pojav's gamepad mapping the same way.

use crate::screens::Screen;
use crate::widgets::TextField;
use crate::{App, GameAction, GameKey, Input, Key, TouchPhase};
use mc_input::pojav::{glfw, Gamepad, LayoutData, MouseButton, Virtual};
use mc_render::{DrawList, TextureId};
use std::path::{Path, PathBuf};

/// Vanilla's mouse turn at the default sensitivity (0.5): `(0.5 * 0.6 + 0.2)^3 * 8 * 0.15`.
const DEGREES_PER_PIXEL: f32 = 0.15;

/// The first layout found: `controlmap/default.json` in our own data folder, then in the
/// Minecraft folder the user picked (an Amethyst home has its layouts there), then any
/// layout in that folder; otherwise Pojav's built-in default.
pub(crate) fn load_layout(dirs: &[PathBuf], log: &mut dyn FnMut(String)) -> LayoutData {
    let mut files: Vec<PathBuf> = dirs.iter().map(|d| d.join("default.json")).collect();
    for d in dirs {
        let mut others: Vec<PathBuf> = std::fs::read_dir(d)
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|x| x == "json"))
                    .collect()
            })
            .unwrap_or_default();
        others.sort();
        files.extend(others);
    }
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        match LayoutData::parse(&text, (1194.0, 834.0)) {
            Ok(l) => {
                log(format!("control layout {}", f.display()));
                return l;
            }
            Err(e) => log(format!("{}: {e}", f.display())),
        }
    }
    LayoutData::default_layout()
}

/// Pojav's gamepad mapping from `controlmap/gamepads/default.json`, or its default.
pub(crate) fn load_gamepad(dirs: &[PathBuf], log: &mut dyn FnMut(String)) -> Gamepad {
    for d in dirs {
        let f = d.join("gamepads").join("default.json");
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        match Gamepad::parse(&text) {
            Ok(g) => {
                log(format!("gamepad mapping {}", f.display()));
                return g;
            }
            Err(e) => log(format!("{}: {e}", f.display())),
        }
    }
    Gamepad::default_mapping()
}

/// Where control layouts are looked for, best first.
pub(crate) fn controlmap_dirs(data_dir: &Path, game: Option<&Path>) -> Vec<PathBuf> {
    let mut v = vec![data_dir.join("controlmap")];
    v.extend(game.map(Path::to_owned));
    v
}

impl App {
    /// A finger on a touch screen: everything goes through Pojav's controls.
    pub(crate) fn touch_event(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32) {
        let t = self.start.elapsed().as_secs_f64();
        self.taps += (phase == TouchPhase::Began) as u64;
        self.sync_controls();
        match phase {
            TouchPhase::Began => self.controls.down(id, x, y, t),
            TouchPhase::Moved => self.controls.moved(id, x, y, t),
            TouchPhase::Ended => self.controls.up(id, x, y, t),
            TouchPhase::Cancelled => self.controls.cancel(id, t),
        }
        self.apply_controls();
    }

    /// A game controller button (GLFW gamepad numbering, triggers 349/350).
    pub fn gamepad_button(&mut self, button: i32, pressed: bool) {
        self.sync_controls();
        self.gamepad.button(&mut self.controls, button, pressed);
        self.apply_controls();
    }

    /// A game controller thumbstick, each axis -1..1 with y up.
    pub fn gamepad_stick(&mut self, left: bool, x: f32, y: f32) {
        self.sync_controls();
        if left {
            self.gamepad.left_stick(&mut self.controls, x, y);
        } else {
            self.gamepad.right_stick(&self.controls, x, y);
        }
        self.apply_controls();
    }

    /// Keep the controls' layout and play/menu state current.
    pub(crate) fn sync_controls(&mut self) {
        let (w, h) = (self.gui_w * self.scale, self.gui_h * self.scale);
        self.controls
            .set_screen(w, h, self.cfg.ui_scale, self.scale);
        self.controls.set_grabbing(self.grabbing());
    }

    /// Whether the game has the cursor (Pojav's `isGrabbing`): playing with no screen open.
    pub(crate) fn grabbing(&self) -> bool {
        matches!(self.screen, Screen::Game) && self.game.as_ref().is_some_and(|g| g.terrain_ready)
    }

    /// Fire the controls' timers, move by the controller's sticks, and act on the results.
    pub(crate) fn update_controls(&mut self) {
        if !self.cfg.touch {
            return;
        }
        self.sync_controls();
        let t = self.start.elapsed().as_secs_f64();
        self.controls.update(t);
        self.gamepad.tick(&mut self.controls, t);
        self.apply_controls();
    }

    fn apply_controls(&mut self) {
        for v in self.controls.take() {
            self.virtual_input(v);
        }
    }

    /// A GLFW key from the controls, as `KeyboardHandler.keyPress` and the key bindings
    /// would take it. Keys the game has no binding for are ignored.
    fn virtual_key(&mut self, code: i32, down: bool) {
        let game_key = match code {
            glfw::W => Some(GameKey::Forward),
            glfw::A => Some(GameKey::Left),
            glfw::S => Some(GameKey::Back),
            glfw::D => Some(GameKey::Right),
            glfw::SPACE => Some(GameKey::Jump),
            glfw::LEFT_SHIFT => Some(GameKey::Sneak),
            glfw::LEFT_CONTROL => Some(GameKey::Sprint),
            _ => None,
        };
        if let Some(k) = game_key {
            self.input(Input::GameKey { key: k, down });
            return;
        }
        if code == glfw::TAB && !self.screen.has_focused_field() {
            self.player_list_held = down;
            return;
        }
        if !down {
            return;
        }
        let input = match code {
            glfw::ESCAPE => Input::Key(Key::Escape),
            glfw::ENTER => Input::Key(Key::Enter),
            glfw::BACKSPACE => Input::Key(Key::Backspace),
            glfw::TAB => Input::Key(Key::Tab),
            glfw::F3 => Input::Key(Key::Debug),
            glfw::E => Input::Action(GameAction::Inventory),
            glfw::F5 => Input::Action(GameAction::CameraType),
            glfw::F => Input::Action(GameAction::SwapHands),
            glfw::Q if self.keys.is_down(GameKey::Sprint) => Input::Action(GameAction::DropStack),
            glfw::Q => Input::Action(GameAction::Drop),
            glfw::T => Input::Key(Key::Chat),
            glfw::SLASH => {
                // keyCommand: chat opened with "/" typed.
                if matches!(self.screen, Screen::Game) {
                    self.screen = Screen::Chat {
                        field: TextField::new("/", 256).focused(),
                    };
                }
                return;
            }
            c if (glfw::KEY_1..glfw::KEY_1 + 9).contains(&c) => {
                Input::Key(Key::Hotbar((c - glfw::KEY_1) as u8))
            }
            _ => return,
        };
        self.input(input);
    }

    /// One keyboard or mouse event from the controls.
    fn virtual_input(&mut self, v: Virtual) {
        let playing = self.grabbing();
        match v {
            Virtual::Key { code, down } => self.virtual_key(code, down),
            Virtual::Mouse { button, down } => {
                if playing {
                    match button {
                        MouseButton::Left => self.input(Input::MouseButton { right: false, down }),
                        MouseButton::Right => self.input(Input::MouseButton { right: true, down }),
                        MouseButton::Middle if down => {
                            self.input(Input::Action(GameAction::PickBlock))
                        }
                        MouseButton::Middle => {}
                    }
                } else {
                    let (x, y) = self
                        .mouse
                        .map_or((0.0, 0.0), |(gx, gy)| (gx * self.scale, gy * self.scale));
                    let button = match button {
                        MouseButton::Left => 0,
                        MouseButton::Right => 1,
                        MouseButton::Middle => 2,
                    };
                    self.input(if down {
                        Input::PointerButton { x, y, button }
                    } else {
                        Input::PointerRelease { x, y, button }
                    });
                }
            }
            Virtual::Look { dx, dy } => {
                if playing {
                    self.turn(dx * DEGREES_PER_PIXEL, dy * DEGREES_PER_PIXEL);
                }
            }
            Virtual::Cursor { x, y } => self.input(Input::PointerMove { x, y }),
            Virtual::Scroll { dy } => self.input(Input::Scroll { lines: dy }),
            Virtual::ToggleKeyboard => {
                if matches!(self.screen, Screen::Game) {
                    self.input(Input::Key(Key::Chat));
                } else {
                    self.keyboard_forced = !self.keyboard_forced;
                }
            }
            Virtual::RuntimeMenu => {
                if matches!(self.screen, Screen::Game) {
                    self.input(Input::Key(Key::Escape));
                }
            }
            Virtual::Haptic { medium } => self.haptics |= 1 << medium as u8,
        }
    }

    /// The controls over everything else, like Pojav's views over the game surface.
    pub(crate) fn draw_touch_controls(&self, d: &mut DrawList) {
        let c = &self.controls;
        // Points to GUI units.
        let k = c.ui_scale / self.scale;
        let white = self.gfx.white;
        for (j, s) in c.joysticks.iter().enumerate() {
            if !c.joystick_visible(j) {
                continue;
            }
            let op = s.data.opacity.max(0.01);
            let r = s.rect;
            let size = r.w.min(r.h);
            let (cx, cy) = ((r.x + r.w / 2.0) * k, (r.y + r.h / 2.0) * k);
            let thumb = size / 4.0;
            // ControlJoystick: the background ring is inset by the thumb; its border is the
            // stroke width plus one point.
            let border = s.data.stroke_width + 1.0;
            let bg = (size - thumb + border / 2.0) / 2.0;
            disc(d, white, cx, cy, bg * k, fade(s.data.bg_color, op));
            ring(
                d,
                white,
                cx,
                cy,
                bg * k,
                border * k,
                fade(s.data.stroke_color, op),
            );
            let (tx, ty) = (cx + s.thumb.0 * k, cy + s.thumb.1 * k);
            disc(d, white, tx, ty, thumb / 2.0 * k, fade(0xFF00_0000, op));
            if s.lock_shown() {
                let l = s.lock_rect();
                let (lx, ly) = ((l.x + l.w / 2.0) * k, (l.y + l.h / 2.0) * k);
                let on = if s.locked { 0xFFFF_FFFF } else { 0xB0FF_FFFF };
                disc(d, white, lx, ly, l.w / 2.0 * k, fade(s.data.bg_color, op));
                lock_icon(d, white, lx, ly, l.w * 0.5 * k, fade(on, op));
            }
        }
        for (i, b) in c.buttons.iter().enumerate() {
            if !c.visible(i) {
                continue;
            }
            let op = b.data.opacity.max(0.01);
            let r = b.rect;
            let (x, y, w, h) = (r.x * k, r.y * k, r.w * k, r.h * k);
            // layer.cornerRadius = min(w, h) / 200 * cornerRadius.
            let radius = (w.min(h) / 200.0 * b.data.corner_radius).min(w.min(h) / 2.0);
            rounded(d, white, x, y, w, h, radius, fade(b.background(), op));
            if b.data.stroke_width > 0.0 {
                rounded_outline(
                    d,
                    white,
                    x,
                    y,
                    w,
                    h,
                    radius,
                    b.data.stroke_width * k,
                    fade(b.data.stroke_color, op),
                );
            }
            // UIButtonTypeSystem fades its title while highlighted.
            let alpha = if b.held && !b.drawer { 0.2 } else { 1.0 };
            self.button_label(d, b.label(), (x, y, w, h), k, fade(0xFFFF_FFFF, op * alpha));
        }
        if c.virtual_mouse && !c.grabbing() {
            let (mx, my) = (c.cursor.0 * k, c.cursor.1 * k);
            pointer(d, white, mx, my, 18.0 * k);
        }
    }

    /// A label in the system font's place: the game font at about 15 points, shrunk to fit.
    fn button_label(
        &self,
        d: &mut DrawList,
        label: &str,
        (x, y, w, h): (f32, f32, f32, f32),
        k: f32,
        color: u32,
    ) {
        let g = &self.gfx;
        let lines: Vec<&str> = label.split('\n').collect();
        let widest = lines.iter().map(|l| g.width(l)).fold(1.0f32, f32::max);
        let s = (1.5 * k).min((w - 4.0 * k) / widest).max(0.1);
        let line_h = 9.0 * s;
        let top = y + (h - line_h * lines.len() as f32) / 2.0 + s;
        for (n, line) in lines.iter().enumerate() {
            let lw = g.width(line) * s;
            let (ox, oy) = (x + (w - lw) / 2.0, top + n as f32 * line_h);
            g.text_transformed_plain(d, line, 0.0, 0.0, color, &|p| {
                [ox + p[0] * s, oy + p[1] * s]
            });
        }
    }
}

/// An ARGB colour with its alpha scaled (UIView.alpha).
fn fade(c: u32, op: f32) -> u32 {
    let a = ((c >> 24) as f32 * op.clamp(0.0, 1.0)).round() as u32;
    (a << 24) | (c & 0x00FF_FFFF)
}

const SEGMENTS: usize = 24;

/// A filled circle as a fan of degenerate quads.
fn disc(d: &mut DrawList, white: TextureId, cx: f32, cy: f32, r: f32, c: u32) {
    arc(d, white, (cx, cy), r, 0.0, std::f32::consts::TAU, c);
}

fn arc(d: &mut DrawList, white: TextureId, (cx, cy): (f32, f32), r: f32, a0: f32, a1: f32, c: u32) {
    let col = crate::gfx::rgba(c);
    for i in 0..SEGMENTS {
        let t0 = a0 + (a1 - a0) * i as f32 / SEGMENTS as f32;
        let t1 = a0 + (a1 - a0) * (i + 1) as f32 / SEGMENTS as f32;
        let p0 = [cx + r * t0.cos(), cy + r * t0.sin()];
        let p1 = [cx + r * t1.cos(), cy + r * t1.sin()];
        d.quad(white, [[cx, cy], p0, p1, p1], [[0.0; 2]; 4], col);
    }
}

fn ring(d: &mut DrawList, white: TextureId, cx: f32, cy: f32, r: f32, width: f32, c: u32) {
    ring_arc(
        d,
        white,
        (cx, cy),
        r,
        width,
        (0.0, std::f32::consts::TAU),
        c,
    );
}

fn ring_arc(
    d: &mut DrawList,
    white: TextureId,
    (cx, cy): (f32, f32),
    r: f32,
    width: f32,
    (a0, a1): (f32, f32),
    c: u32,
) {
    let col = crate::gfx::rgba(c);
    let (ro, ri) = (r, (r - width).max(0.0));
    for i in 0..SEGMENTS {
        let t0 = a0 + (a1 - a0) * i as f32 / SEGMENTS as f32;
        let t1 = a0 + (a1 - a0) * (i + 1) as f32 / SEGMENTS as f32;
        let p = |rr: f32, t: f32| [cx + rr * t.cos(), cy + rr * t.sin()];
        d.quad(
            white,
            [p(ri, t0), p(ro, t0), p(ro, t1), p(ri, t1)],
            [[0.0; 2]; 4],
            col,
        );
    }
}

/// The centres and angles of a rounded rectangle's four corners.
fn corners(x: f32, y: f32, w: f32, h: f32, r: f32) -> [((f32, f32), f32); 4] {
    use std::f32::consts::{FRAC_PI_2, PI};
    [
        ((x + r, y + r), PI),
        ((x + w - r, y + r), -FRAC_PI_2),
        ((x + w - r, y + h - r), 0.0),
        ((x + r, y + h - r), FRAC_PI_2),
    ]
}

/// A rectangle with corners of radius `r` (CALayer.cornerRadius).
#[allow(clippy::too_many_arguments)]
fn rounded(d: &mut DrawList, white: TextureId, x: f32, y: f32, w: f32, h: f32, r: f32, c: u32) {
    let col = crate::gfx::rgba(c);
    if r <= 0.0 {
        d.rect(white, x, y, w, h, [0.0; 2], [1.0; 2], col);
        return;
    }
    d.rect(white, x + r, y, w - 2.0 * r, h, [0.0; 2], [1.0; 2], col);
    d.rect(white, x, y + r, r, h - 2.0 * r, [0.0; 2], [1.0; 2], col);
    d.rect(
        white,
        x + w - r,
        y + r,
        r,
        h - 2.0 * r,
        [0.0; 2],
        [1.0; 2],
        col,
    );
    for (centre, a) in corners(x, y, w, h, r) {
        arc(d, white, centre, r, a, a + std::f32::consts::FRAC_PI_2, c);
    }
}

/// CALayer's border: drawn inside the bounds, following the corners.
#[allow(clippy::too_many_arguments)]
fn rounded_outline(
    d: &mut DrawList,
    white: TextureId,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    width: f32,
    c: u32,
) {
    let col = crate::gfx::rgba(c);
    let (uv0, uv1) = ([0.0; 2], [1.0; 2]);
    d.rect(white, x + r, y, w - 2.0 * r, width, uv0, uv1, col);
    d.rect(
        white,
        x + r,
        y + h - width,
        w - 2.0 * r,
        width,
        uv0,
        uv1,
        col,
    );
    d.rect(white, x, y + r, width, h - 2.0 * r, uv0, uv1, col);
    d.rect(
        white,
        x + w - width,
        y + r,
        width,
        h - 2.0 * r,
        uv0,
        uv1,
        col,
    );
    if r > 0.0 {
        for (centre, a) in corners(x, y, w, h, r) {
            let span = (a, a + std::f32::consts::FRAC_PI_2);
            ring_arc(d, white, centre, r, width.min(r), span, c);
        }
    }
}

/// The forward lock's padlock (SF Symbol "lock"): a body with a shackle.
fn lock_icon(d: &mut DrawList, white: TextureId, cx: f32, cy: f32, size: f32, c: u32) {
    let col = crate::gfx::rgba(c);
    let (bw, bh) = (size * 0.8, size * 0.55);
    let top = cy - size * 0.05;
    d.rect(white, cx - bw / 2.0, top, bw, bh, [0.0; 2], [1.0; 2], col);
    let r = size * 0.28;
    ring_arc(
        d,
        white,
        (cx, top),
        r,
        size * 0.1,
        (std::f32::consts::PI, std::f32::consts::TAU),
        c,
    );
}

/// The virtual mouse: an arrow with its tip at the cursor.
fn pointer(d: &mut DrawList, white: TextureId, x: f32, y: f32, size: f32) {
    let s = size;
    let outline = crate::gfx::rgba(0xFF00_0000);
    let fill = crate::gfx::rgba(0xFFFF_FFFF);
    let tri = |d: &mut DrawList, pts: [[f32; 2]; 3], c| {
        d.quad(white, [pts[0], pts[1], pts[2], pts[2]], [[0.0; 2]; 4], c);
    };
    tri(d, [[x, y], [x, y + s], [x + s * 0.7, y + s * 0.7]], outline);
    let i = s * 0.12;
    tri(
        d,
        [
            [x + i * 0.5, y + i * 1.3],
            [x + i * 0.5, y + s - i * 1.6],
            [x + s * 0.7 - i * 1.5, y + s * 0.7 - i * 0.6],
        ],
        fill,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_are_found_in_order() {
        let root = std::env::temp_dir().join(format!("mcrs-ctl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let ours = root.join("data");
        let theirs = root.join("Amethyst").join("controlmap");
        std::fs::create_dir_all(theirs.join("gamepads")).unwrap();
        let user = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/pojav/");
        std::fs::copy(
            format!("{user}touch-layout-v7.json"),
            theirs.join("mine.json"),
        )
        .unwrap();
        std::fs::copy(
            format!("{user}gamepad.json"),
            theirs.join("gamepads/default.json"),
        )
        .unwrap();
        let dirs = controlmap_dirs(&ours, Some(&theirs));
        let mut log = |_: String| {};
        assert_eq!(load_layout(&dirs, &mut log).buttons.len(), 50);
        let _ = load_gamepad(&dirs, &mut log);
        // Nothing anywhere: Pojav's default.
        let none = controlmap_dirs(&root.join("empty"), None);
        assert_eq!(load_layout(&none, &mut log).buttons.len(), 11);
        assert_eq!(fade(0x8000_0000, 0.5), 0x4000_0000);
        std::fs::remove_dir_all(&root).ok();
    }
}
