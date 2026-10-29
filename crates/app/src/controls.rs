//! Touch devices: PojavLauncher's on-screen controls (`mc_input::pojav`) feed the same key and
//! mouse handling as a desktop keyboard and mouse, and are drawn over the game like Pojav's
//! UIKit buttons (translucent black pills with white labels).

use crate::screens::Screen;
use crate::{App, GameKey, Input, Key, TouchPhase};
use mc_input::pojav::{MouseButton, Special, VKey, Virtual, BUTTON_BG, TOGGLE_ON_BG};
use mc_render::DrawList;

/// Vanilla's mouse turn at the default sensitivity (0.5): `(0.5 * 0.6 + 0.2)^3 * 8 * 0.15`.
const DEGREES_PER_PIXEL: f32 = 0.15;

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

    /// Fire the controls' timers and act on what they produced.
    pub(crate) fn update_controls(&mut self) {
        if !self.cfg.touch {
            return;
        }
        self.sync_controls();
        self.controls.update(self.start.elapsed().as_secs_f64());
        self.apply_controls();
    }

    fn apply_controls(&mut self) {
        for v in self.controls.take() {
            self.virtual_input(v);
        }
    }

    /// One keyboard or mouse event from the controls.
    fn virtual_input(&mut self, v: Virtual) {
        let playing = self.grabbing();
        match v {
            Virtual::Key { key, down } => {
                let game_key = match key {
                    VKey::W => Some(GameKey::Forward),
                    VKey::A => Some(GameKey::Left),
                    VKey::S => Some(GameKey::Back),
                    VKey::D => Some(GameKey::Right),
                    VKey::Space => Some(GameKey::Jump),
                    VKey::LeftShift => Some(GameKey::Sneak),
                    VKey::LeftControl => Some(GameKey::Sprint),
                    _ => None,
                };
                if let Some(k) = game_key {
                    self.input(Input::GameKey { key: k, down });
                    return;
                }
                if key == VKey::Tab {
                    self.player_list_held = down;
                    return;
                }
                if !down {
                    return;
                }
                let input = match key {
                    VKey::E => Input::Action(crate::GameAction::Inventory),
                    VKey::Escape => Input::Key(Key::Escape),
                    VKey::F5 => Input::Action(crate::GameAction::CameraType),
                    VKey::F3 => Input::Key(Key::Debug),
                    VKey::T => Input::Key(Key::Chat),
                    VKey::Q => Input::Action(crate::GameAction::Drop),
                    VKey::F => Input::Action(crate::GameAction::SwapHands),
                    VKey::Hotbar(n) => Input::Key(Key::Hotbar(n)),
                    _ => return,
                };
                self.input(input);
            }
            Virtual::Mouse { button, down } => {
                if playing {
                    match button {
                        MouseButton::Left => self.input(Input::MouseButton { right: false, down }),
                        MouseButton::Right => self.input(Input::MouseButton { right: true, down }),
                        MouseButton::Middle if down => {
                            self.input(Input::Action(crate::GameAction::PickBlock))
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
        if c.buttons.is_empty() {
            return;
        }
        // Points to GUI units.
        let k = c.ui_scale / self.scale;
        let g = &self.gfx;
        if c.joystick_visible() {
            let j = c.joystick;
            let (cx, cy) = ((j.x + j.w / 2.0) * k, (j.y + j.h / 2.0) * k);
            let thumb = j.w / 4.0;
            let bg = (j.w - thumb + 0.5) / 2.0;
            disc(d, g.white, cx, cy, bg * k, BUTTON_BG);
            ring(d, g.white, cx, cy, bg * k, 1.0 * k, BUTTON_BG);
            let (tx, ty) = (cx + c.thumb.0 * k, cy + c.thumb.1 * k);
            disc(d, g.white, tx, ty, thumb / 2.0 * k, 0xFF00_0000);
        }
        for (i, b) in c.buttons.iter().enumerate() {
            if !c.visible(i) {
                continue;
            }
            let r = b.rect;
            let (x, y, w, h) = (r.x * k, r.y * k, r.w * k, r.h * k);
            let bg = if b.toggle && b.on {
                TOGGLE_ON_BG
            } else {
                BUTTON_BG
            };
            pill(d, g.white, x, y, w, h, bg);
            if b.stroke > 0.0 {
                pill_outline(d, g.white, x, y, w, h, b.stroke * k, 0xFFFF_FFFF);
            }
            // UIButtonTypeSystem fades its title while highlighted.
            let color = if b.held && !(b.action == Special::Drawer) {
                0x33FF_FFFF
            } else {
                0xFFFF_FFFF
            };
            self.button_label(d, b.label, x, y, w, h, k, color);
        }
        if c.virtual_mouse && !c.grabbing() {
            let (mx, my) = (c.cursor.0 * k, c.cursor.1 * k);
            pointer(d, g.white, mx, my, 18.0 * k);
        }
    }

    /// A label in the system font's place: the game font at about 15 points, shrunk to fit.
    #[allow(clippy::too_many_arguments)]
    fn button_label(
        &self,
        d: &mut DrawList,
        label: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        k: f32,
        color: u32,
    ) {
        let g = &self.gfx;
        let lines: Vec<&str> = label.split('\n').collect();
        let widest = lines.iter().map(|l| g.width(l)).fold(1.0f32, f32::max);
        let mut s = 1.5 * k;
        s = s.min((w - 4.0 * k) / widest);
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

const SEGMENTS: usize = 24;

/// A filled circle as a fan of degenerate quads.
fn disc(d: &mut DrawList, white: mc_render::TextureId, cx: f32, cy: f32, r: f32, c: u32) {
    arc(d, white, cx, cy, r, 0.0, std::f32::consts::TAU, c);
}

#[allow(clippy::too_many_arguments)]
fn arc(
    d: &mut DrawList,
    white: mc_render::TextureId,
    cx: f32,
    cy: f32,
    r: f32,
    a0: f32,
    a1: f32,
    c: u32,
) {
    let col = crate::gfx::rgba(c);
    let n = SEGMENTS;
    for i in 0..n {
        let t0 = a0 + (a1 - a0) * i as f32 / n as f32;
        let t1 = a0 + (a1 - a0) * (i + 1) as f32 / n as f32;
        let p0 = [cx + r * t0.cos(), cy + r * t0.sin()];
        let p1 = [cx + r * t1.cos(), cy + r * t1.sin()];
        d.quad(white, [[cx, cy], p0, p1, p1], [[0.0; 2]; 4], col);
    }
}

#[allow(clippy::too_many_arguments)]
fn ring(
    d: &mut DrawList,
    white: mc_render::TextureId,
    cx: f32,
    cy: f32,
    r: f32,
    width: f32,
    c: u32,
) {
    ring_arc(d, white, cx, cy, r, width, 0.0, std::f32::consts::TAU, c);
}

#[allow(clippy::too_many_arguments)]
fn ring_arc(
    d: &mut DrawList,
    white: mc_render::TextureId,
    cx: f32,
    cy: f32,
    r: f32,
    width: f32,
    a0: f32,
    a1: f32,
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

/// `cornerRadius` 100 %: a rectangle with half-circle ends on its shorter side.
fn pill(d: &mut DrawList, white: mc_render::TextureId, x: f32, y: f32, w: f32, h: f32, c: u32) {
    use std::f32::consts::{FRAC_PI_2, PI};
    let r = w.min(h) / 2.0;
    let col = crate::gfx::rgba(c);
    if w >= h {
        d.rect(white, x + r, y, w - 2.0 * r, h, [0.0; 2], [1.0; 2], col);
        arc(d, white, x + r, y + r, r, FRAC_PI_2, FRAC_PI_2 + PI, c);
        arc(d, white, x + w - r, y + r, r, -FRAC_PI_2, FRAC_PI_2, c);
    } else {
        d.rect(white, x, y + r, w, h - 2.0 * r, [0.0; 2], [1.0; 2], col);
        arc(d, white, x + r, y + r, r, PI, 2.0 * PI, c);
        arc(d, white, x + r, y + h - r, r, 0.0, PI, c);
    }
}

#[allow(clippy::too_many_arguments)]
fn pill_outline(
    d: &mut DrawList,
    white: mc_render::TextureId,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    width: f32,
    c: u32,
) {
    use std::f32::consts::{FRAC_PI_2, PI};
    let r = w.min(h) / 2.0;
    let col = crate::gfx::rgba(c);
    // Wide pills only (the drawer button).
    d.rect(white, x + r, y, w - 2.0 * r, width, [0.0; 2], [1.0; 2], col);
    d.rect(
        white,
        x + r,
        y + h - width,
        w - 2.0 * r,
        width,
        [0.0; 2],
        [1.0; 2],
        col,
    );
    ring_arc(
        d,
        white,
        x + r,
        y + r,
        r,
        width,
        FRAC_PI_2,
        FRAC_PI_2 + PI,
        c,
    );
    ring_arc(
        d,
        white,
        x + w - r,
        y + r,
        r,
        width,
        -FRAC_PI_2,
        FRAC_PI_2,
        c,
    );
}

/// The virtual mouse: an arrow with its tip at the cursor.
fn pointer(d: &mut DrawList, white: mc_render::TextureId, x: f32, y: f32, size: f32) {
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
