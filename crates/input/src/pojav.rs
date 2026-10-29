//! On-screen controls copied from PojavLauncher for iOS (Amethyst): its built-in default
//! layout (`generateAndSaveDefaultControl`), its joystick (`ControlJoystick`) and its surface
//! gestures (`SurfaceViewController`). Like Pojav, the controls only emulate a keyboard and
//! mouse; the game reads the resulting key and mouse events.
//!
//! Gestures on the free screen while playing: dragging turns the camera; a tap is a right
//! click (use / place); holding still for 0.4 s holds the left button (break / attack) until
//! the finger lifts. On the hotbar: a tap selects the slot, holding drops (Q), a double tap
//! on the same slot swaps hands (F). In menus the finger moves the cursor, a tap is a left
//! click, holding drags with the left button, and two fingers scroll. Holding two fingers
//! toggles the keyboard.
//!
//! Positions are in points (UIKit units); front-ends pass physical pixels and the screen's
//! pixels-per-point.

/// Keys the controls press, named after the GLFW keys Pojav sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VKey {
    W,
    A,
    S,
    D,
    Space,
    LeftShift,
    LeftControl,
    E,
    Escape,
    F5,
    F3,
    T,
    Tab,
    Q,
    F,
    /// Number keys 1-9 (0-based slot).
    Hotbar(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// What the controls did, in keyboard-and-mouse terms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Virtual {
    Key {
        key: VKey,
        down: bool,
    },
    Mouse {
        button: MouseButton,
        down: bool,
    },
    /// Camera motion while playing, in pixels (vanilla turns 0.15 degrees per pixel at the
    /// default sensitivity).
    Look {
        dx: f32,
        dy: f32,
    },
    /// The menu cursor moved to a point (physical pixels).
    Cursor {
        x: f32,
        y: f32,
    },
    /// Menu scroll, in GLFW scroll units (positive y scrolls up).
    Scroll {
        dy: f32,
    },
    /// Show or hide the on-screen keyboard.
    ToggleKeyboard,
    /// Pojav's "Runtime Menu" button.
    RuntimeMenu,
    /// A light (button, tap) or medium (long press) haptic tap.
    Haptic {
        medium: bool,
    },
}

/// What a button does when pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Special {
    Key(VKey),
    Mouse(MouseButton),
    Menu,
    ToggleControls,
    VirtualMouse,
    Keyboard,
    /// Opens or closes the drawer's buttons.
    Drawer,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

/// One button of the layout.
#[derive(Clone, Debug)]
pub struct Button {
    pub label: &'static str,
    pub action: Special,
    pub rect: Rect,
    pub toggle: bool,
    pub swipeable: bool,
    pub in_game: bool,
    pub in_menu: bool,
    /// White outline width in points (only the drawer has one).
    pub stroke: f32,
    /// Shown only while the drawer is open.
    pub in_drawer: bool,
    /// Toggle buttons: currently on.
    pub on: bool,
    /// Currently held by a finger (drawn with a faded label, like a highlighted UIButton).
    pub held: bool,
}

/// `ControlButton` corner radius 100 %: fully rounded ends.
pub const BUTTON_BG: u32 = 0x4D00_0000;
/// A toggle that is on takes the view's tint (system blue) at the background's alpha.
pub const TOGGLE_ON_BG: u32 = 0x4D00_7AFF;

const B: f32 = 69.6;
const R: f32 = 104.8;
const M: f32 = 2.0;
const STICK: f32 = 204.8;
/// `control.press_duration`.
pub const PRESS_SECONDS: f64 = 0.4;
/// UILongPressGestureRecognizer's default for the two-finger keyboard gesture.
const TWO_FINGER_PRESS_SECONDS: f64 = 0.5;
/// UILongPressGestureRecognizer.allowableMovement.
const LONG_PRESS_SLOP: f32 = 10.0;
/// UITapGestureRecognizer's window for the second tap of a double tap.
const DOUBLE_TAP_SECONDS: f64 = 0.35;
/// Pojav releases a tapped mouse button after 33 ms.
const CLICK_SECONDS: f64 = 0.033;
/// `ControlJoystick` ignores the inner 35 % of its travel.
const DEAD_ZONE: f32 = 0.35;

/// The built-in default layout for a screen of `w` x `h` points.
pub fn default_layout(w: f32, h: f32) -> Vec<Button> {
    let b = |label, action, x, y, bw, bh, toggle, swipeable, in_game, in_menu| Button {
        label,
        action,
        rect: Rect { x, y, w: bw, h: bh },
        toggle,
        swipeable,
        in_game,
        in_menu,
        stroke: 0.0,
        in_drawer: false,
        on: false,
        held: false,
    };
    use Special::*;
    let top = 0.002_685_546_9 * h;
    let mut v = vec![
        b(
            "Jump",
            Key(VKey::Space),
            0.948_784_95 * w - B,
            0.311_310_14 * h + B + M,
            B,
            B,
            false,
            false,
            true,
            false,
        ),
        b(
            "Runtime\nMenu",
            Menu,
            w - B - R - M,
            0.0,
            R,
            39.2,
            false,
            false,
            true,
            true,
        ),
        b(
            "Shift",
            Key(VKey::LeftShift),
            0.948_784_95 * w - B,
            0.311_310_14 * h,
            B,
            B,
            true,
            false,
            true,
            true,
        ),
        b(
            "Right\nClick",
            Mouse(MouseButton::Right),
            0.875_615_4 * w - B,
            0.817_849_8 * h - B,
            B,
            B,
            false,
            true,
            true,
            true,
        ),
        b(
            "Left\nClick",
            Mouse(MouseButton::Left),
            0.775_639_7 * w - B,
            0.822_488_5 * h - B,
            B,
            B,
            false,
            true,
            true,
            true,
        ),
        b(
            "Middle\nClick",
            Mouse(MouseButton::Middle),
            0.835_483_73 * w - B,
            0.677_987_75 * h - B,
            B,
            B,
            false,
            true,
            true,
            true,
        ),
        b(
            "Sprint",
            Key(VKey::LeftControl),
            0.948_784_95 * w - 2.0 * B - M,
            0.311_310_14 * h,
            B,
            B,
            true,
            false,
            true,
            false,
        ),
        b(
            "Hide\nGUI",
            ToggleControls,
            w - B,
            0.0,
            B,
            40.0,
            false,
            false,
            true,
            true,
        ),
        b(
            "Pause",
            Key(VKey::Escape),
            w - B - 2.0 * R - 2.0 * M,
            0.0,
            R,
            39.2,
            false,
            false,
            true,
            false,
        ),
        b(
            "Inventory",
            Key(VKey::E),
            w - B - 2.0 * R - 3.0 * M - 100.0,
            0.0,
            100.0,
            40.0,
            false,
            false,
            true,
            false,
        ),
        b(
            "Exit\nMenu",
            Key(VKey::Escape),
            w - B - 2.0 * R - 2.0 * M,
            0.0,
            R,
            39.2,
            false,
            false,
            false,
            true,
        ),
    ];
    let mut more = b(
        "More", Drawer, 0.0, 0.0, 96.0, 40.0, false, false, true, true,
    );
    more.stroke = 1.5;
    v.push(more);
    let col = |i: f32| i * (96.0 + M);
    for (label, action, x, y, toggle) in [
        ("Third\nperson", Key(VKey::F5), col(1.0), top, false),
        ("Debug\nMenu", Key(VKey::F3), col(3.0), top, false),
        (
            "Mouse\nToggle",
            VirtualMouse,
            col(2.0),
            top + 40.0 + M,
            false,
        ),
        ("Chat", Key(VKey::T), col(0.0), top + 40.0 + M, false),
        ("Keyboard", Keyboard, col(1.0), top + 40.0 + M, false),
        ("Player\nList", Key(VKey::Tab), col(2.0), top, true),
    ] {
        let mut c = b(label, action, x, y, 96.0, 40.0, toggle, false, true, true);
        c.in_drawer = true;
        v.push(c);
    }
    v
}

/// The joystick's square, in points.
pub fn joystick_rect(w: f32, h: f32) -> Rect {
    Rect {
        x: 0.023_266_31 * w,
        y: 0.975_341_8 * h - STICK,
        w: STICK,
        h: STICK,
    }
}

#[derive(Clone, Copy, Debug)]
struct Surface {
    id: u64,
    start: (f32, f32),
    last: (f32, f32),
    last_t: f64,
    t0: f64,
    /// `shouldTriggerClick`: still inside the 5-point box around the first contact.
    click: bool,
    /// Moved more than the long press allows before it began.
    long_failed: bool,
    long_began: bool,
    /// The hotbar slot under the finger when it went down.
    hotbar: Option<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct PojavControls {
    /// Screen size in points and pixels per point.
    pub w: f32,
    pub h: f32,
    pub ui_scale: f32,
    /// Minecraft's GUI scale, in pixels per GUI unit (for the hotbar).
    pub gui_scale: f32,
    pub buttons: Vec<Button>,
    pub joystick: Rect,
    /// Thumb offset from the joystick's centre, in points.
    pub thumb: (f32, f32),
    stick_touch: Option<u64>,
    direction: Option<u8>,
    /// Buttons held by fingers: (touch, button index).
    pressed: Vec<(u64, usize)>,
    pub drawer_open: bool,
    /// "Hide GUI": everything but that button is hidden.
    pub hidden: bool,
    /// Menu cursor moves like a trackpad and is drawn.
    pub virtual_mouse: bool,
    /// Virtual mouse position in points.
    pub cursor: (f32, f32),
    /// Playing (cursor grabbed) rather than in a menu.
    grabbing: bool,
    primary: Option<Surface>,
    hotbar_touch: Option<Surface>,
    /// Other fingers on the free screen (for the two-finger gestures).
    others: Vec<(u64, (f32, f32), f64)>,
    two_finger_fired: bool,
    last_hotbar_tap: Option<(u8, f64)>,
    /// Timed releases (the 33 ms clicks).
    timers: Vec<(f64, Virtual)>,
    out: Vec<Virtual>,
}

impl PojavControls {
    /// Lay the controls out for a screen of `px_w` x `px_h` pixels.
    pub fn set_screen(&mut self, px_w: f32, px_h: f32, ui_scale: f32, gui_scale: f32) {
        let ui_scale = ui_scale.max(0.5);
        let (w, h) = (px_w / ui_scale, px_h / ui_scale);
        self.gui_scale = gui_scale;
        if (w, h, ui_scale) == (self.w, self.h, self.ui_scale) && !self.buttons.is_empty() {
            return;
        }
        let old = std::mem::take(&mut self.buttons);
        self.buttons = default_layout(w, h);
        for (b, o) in self.buttons.iter_mut().zip(old) {
            b.on = o.on;
        }
        self.w = w;
        self.h = h;
        self.ui_scale = ui_scale;
        self.joystick = joystick_rect(w, h);
        if self.cursor == (0.0, 0.0) {
            self.cursor = (w / 2.0, h / 2.0);
        }
    }

    /// Switch between playing and menus (`isGrabbing`).
    pub fn set_grabbing(&mut self, grabbing: bool) {
        if grabbing == self.grabbing {
            return;
        }
        self.grabbing = grabbing;
        // Buttons that don't exist on the other side are let go.
        let gone: Vec<(u64, usize)> = self
            .pressed
            .iter()
            .copied()
            .filter(|&(_, i)| !self.visible(i))
            .collect();
        for (id, i) in gone {
            self.release_button(id, i, true);
        }
        if !grabbing {
            self.release_stick();
        }
    }

    pub fn grabbing(&self) -> bool {
        self.grabbing
    }

    /// Whether button `i` is drawn and takes touches right now.
    pub fn visible(&self, i: usize) -> bool {
        let b = &self.buttons[i];
        if self.hidden && b.action != Special::ToggleControls {
            return false;
        }
        if b.in_drawer && !self.drawer_open {
            return false;
        }
        if self.grabbing {
            b.in_game
        } else {
            b.in_menu
        }
    }

    pub fn joystick_visible(&self) -> bool {
        self.grabbing && !self.hidden
    }

    fn to_pt(&self, x: f32, y: f32) -> (f32, f32) {
        (x / self.ui_scale, y / self.ui_scale)
    }

    /// `callback_SurfaceViewController_touchHotbar`: the slot under a point (pixels).
    fn hotbar_at(&self, px: f32, py: f32) -> Option<u8> {
        if !self.grabbing {
            return None;
        }
        let (sw, sh) = (self.w * self.ui_scale, self.h * self.ui_scale);
        let bar_h = (self.gui_scale * 20.0) as i32 as f32;
        if py < sh - bar_h {
            return None;
        }
        let bar_w = (self.gui_scale * 180.0) as i32 as f32;
        let bar_x = (sw as i32 / 2) as f32 - (bar_w as i32 / 2) as f32;
        if px < bar_x || px >= bar_x + bar_w {
            return None;
        }
        Some((((px - bar_x) / bar_w * 9.0) as u8).min(8))
    }

    fn emit(&mut self, v: Virtual) {
        self.out.push(v);
    }

    /// A finger went down at (x, y) pixels at time `t` seconds.
    pub fn down(&mut self, id: u64, x: f32, y: f32, t: f64) {
        let (px, py) = self.to_pt(x, y);
        // Topmost view first: buttons were added after the joystick, drawer children last.
        if let Some(i) = (0..self.buttons.len())
            .rev()
            .find(|&i| self.visible(i) && self.buttons[i].rect.contains(px, py))
        {
            self.press_button(id, i);
            return;
        }
        if self.joystick_visible() && self.stick_touch.is_none() && self.joystick.contains(px, py) {
            self.stick_touch = Some(id);
            self.move_stick(px, py);
            return;
        }
        let s = Surface {
            id,
            start: (px, py),
            last: (px, py),
            last_t: t,
            t0: t,
            click: true,
            long_failed: false,
            long_began: false,
            hotbar: self.hotbar_at(x, y),
        };
        if s.hotbar.is_some() {
            if self.hotbar_touch.is_none() {
                self.hotbar_touch = Some(s);
            }
        } else if self.primary.is_none() {
            self.primary = Some(s);
            if !self.grabbing {
                self.cursor_to(px, py, false);
            }
        } else {
            self.others.push((id, (px, py), t));
        }
    }

    pub fn moved(&mut self, id: u64, x: f32, y: f32, t: f64) {
        let (px, py) = self.to_pt(x, y);
        if self.stick_touch == Some(id) {
            self.move_stick(px, py);
            return;
        }
        if self.pressed.iter().any(|&(tid, _)| tid == id) {
            self.swipe(id, px, py);
            return;
        }
        if let Some(s) = self.hotbar_touch.as_mut().filter(|s| s.id == id) {
            track(s, px, py);
            return;
        }
        if let Some(mut s) = self.primary.filter(|s| s.id == id) {
            let (lx, ly) = s.last;
            track(&mut s, px, py);
            let dt = (t - s.last_t).max(1e-3);
            s.last_t = t;
            self.primary = Some(s);
            if self.grabbing {
                let k = self.ui_scale;
                self.emit(Virtual::Look {
                    dx: (px - lx) * k,
                    dy: (py - ly) * k,
                });
            } else {
                self.cursor_to(px - lx, py - ly, true);
                if let Some(&(_, (ox, oy), ot)) = self.others.first() {
                    // Two-finger pan: velocity over the view's height, per event.
                    let _ = (ox, oy, ot);
                    let vy = (py - ly) as f64 / dt;
                    self.emit(Virtual::Scroll {
                        dy: (vy / self.h as f64) as f32,
                    });
                }
            }
            return;
        }
        if let Some(o) = self.others.iter_mut().find(|o| o.0 == id) {
            o.1 = (px, py);
        }
    }

    pub fn up(&mut self, id: u64, x: f32, y: f32, t: f64) {
        let (px, py) = self.to_pt(x, y);
        self.end(id, Some((px, py)), t);
    }

    /// The system took the touch.
    pub fn cancel(&mut self, id: u64, t: f64) {
        self.end(id, None, t);
    }

    fn end(&mut self, id: u64, at: Option<(f32, f32)>, t: f64) {
        if self.stick_touch == Some(id) {
            self.release_stick();
            return;
        }
        if let Some(&(_, i)) = self.pressed.iter().find(|&&(tid, _)| tid == id) {
            let inside = at.is_some_and(|(x, y)| self.buttons[i].rect.contains(x, y));
            self.release_button(id, i, !inside);
            return;
        }
        if let Some(s) = self.hotbar_touch.filter(|s| s.id == id) {
            self.hotbar_touch = None;
            let slot = s.hotbar.unwrap_or(0);
            if s.long_began {
                self.emit(Virtual::Key {
                    key: VKey::Q,
                    down: false,
                });
            } else if s.click && at.is_some() {
                self.emit(Virtual::Haptic { medium: false });
                self.emit(Virtual::Key {
                    key: VKey::Hotbar(slot),
                    down: true,
                });
                self.emit(Virtual::Key {
                    key: VKey::Hotbar(slot),
                    down: false,
                });
                match self.last_hotbar_tap {
                    Some((last, lt)) if last == slot && t - lt <= DOUBLE_TAP_SECONDS => {
                        self.emit(Virtual::Key {
                            key: VKey::F,
                            down: true,
                        });
                        self.emit(Virtual::Key {
                            key: VKey::F,
                            down: false,
                        });
                        self.last_hotbar_tap = None;
                    }
                    _ => self.last_hotbar_tap = Some((slot, t)),
                }
            }
            return;
        }
        if let Some(s) = self.primary.filter(|s| s.id == id) {
            self.primary = None;
            if s.long_began {
                self.emit(Virtual::Haptic { medium: true });
                self.emit(Virtual::Mouse {
                    button: MouseButton::Left,
                    down: false,
                });
            } else if s.click && at.is_some() && self.others.is_empty() && !self.two_finger_fired {
                // surfaceOnClick: right click while playing, left click in menus.
                let button = if self.grabbing {
                    MouseButton::Right
                } else {
                    MouseButton::Left
                };
                self.emit(Virtual::Haptic { medium: false });
                self.emit(Virtual::Mouse { button, down: true });
                self.timers.push((
                    t + CLICK_SECONDS,
                    Virtual::Mouse {
                        button,
                        down: false,
                    },
                ));
            }
            // The next finger still down becomes the primary one, as UIKit would report it.
            if self.others.is_empty() {
                self.two_finger_fired = false;
            }
            return;
        }
        self.others.retain(|o| o.0 != id);
        if self.others.is_empty() && self.primary.is_none() {
            self.two_finger_fired = false;
        }
    }

    /// Fire long presses and timed releases due by `t`.
    pub fn update(&mut self, t: f64) {
        if let Some(mut s) = self.hotbar_touch {
            if !s.long_began && !s.long_failed && t - s.t0 >= PRESS_SECONDS {
                s.long_began = true;
                s.click = false;
                self.hotbar_touch = Some(s);
                self.emit(Virtual::Haptic { medium: true });
                self.emit(Virtual::Key {
                    key: VKey::Q,
                    down: true,
                });
            }
        }
        if let Some(mut s) = self.primary {
            if !s.long_began
                && !s.long_failed
                && self.others.is_empty()
                && t - s.t0 >= PRESS_SECONDS
            {
                s.long_began = true;
                s.click = false;
                self.primary = Some(s);
                self.emit(Virtual::Haptic { medium: true });
                self.emit(Virtual::Mouse {
                    button: MouseButton::Left,
                    down: true,
                });
            }
            if !self.two_finger_fired
                && !s.long_began
                && self
                    .others
                    .first()
                    .is_some_and(|o| t - o.2.max(s.t0) >= TWO_FINGER_PRESS_SECONDS)
            {
                self.two_finger_fired = true;
                self.emit(Virtual::ToggleKeyboard);
            }
        }
        let mut due = Vec::new();
        self.timers.retain(|&(at, v)| {
            if at <= t {
                due.push(v);
                false
            } else {
                true
            }
        });
        self.out.extend(due);
    }

    /// Everything the controls did since the last call.
    pub fn take(&mut self) -> Vec<Virtual> {
        std::mem::take(&mut self.out)
    }

    /// Let go of everything (a screen opened or the app lost focus).
    pub fn cancel_all(&mut self) {
        for (id, i) in self.pressed.clone() {
            self.release_button(id, i, true);
        }
        self.release_stick();
        if self.primary.is_some_and(|s| s.long_began) {
            self.emit(Virtual::Mouse {
                button: MouseButton::Left,
                down: false,
            });
        }
        if self.hotbar_touch.is_some_and(|s| s.long_began) {
            self.emit(Virtual::Key {
                key: VKey::Q,
                down: false,
            });
        }
        self.primary = None;
        self.hotbar_touch = None;
        self.others.clear();
    }

    fn cursor_to(&mut self, x: f32, y: f32, relative: bool) {
        if self.virtual_mouse {
            if relative {
                self.cursor.0 = (self.cursor.0 + x).clamp(0.0, self.w);
                self.cursor.1 = (self.cursor.1 + y).clamp(0.0, self.h);
            }
        } else if relative {
            let (lx, ly) = self.primary.map_or((x, y), |s| s.last);
            self.cursor = (lx, ly);
        } else {
            self.cursor = (x, y);
        }
        let k = self.ui_scale;
        self.emit(Virtual::Cursor {
            x: self.cursor.0 * k,
            y: self.cursor.1 * k,
        });
    }

    fn press_button(&mut self, id: u64, i: usize) {
        self.emit(Virtual::Haptic { medium: false });
        self.pressed.push((id, i));
        self.buttons[i].held = true;
        // Toggles act when lifted (executebtn_up).
        if !self.buttons[i].toggle {
            self.act(i, true);
        }
    }

    /// `executebtn_up`: release, or flip a toggle when lifted inside it.
    fn release_button(&mut self, id: u64, i: usize, outside: bool) {
        self.pressed.retain(|&(tid, _)| tid != id);
        self.buttons[i].held = self.pressed.iter().any(|&(_, j)| j == i);
        if !self.buttons[i].toggle {
            self.act(i, false);
            return;
        }
        if outside {
            return;
        }
        let on = !self.buttons[i].on;
        self.buttons[i].on = on;
        self.act(i, on);
        self.emit(Virtual::Haptic { medium: false });
    }

    /// `executebtn_swipe`: sliding onto another swipeable button moves the press there.
    fn swipe(&mut self, id: u64, x: f32, y: f32) {
        let Some(&(_, cur)) = self.pressed.iter().find(|&&(tid, _)| tid == id) else {
            return;
        };
        if !self.buttons[cur].swipeable {
            return;
        }
        let next = (0..self.buttons.len()).find(|&j| {
            j != cur
                && self.buttons[j].swipeable
                && self.visible(j)
                && self.buttons[j].rect.contains(x, y)
        });
        if let Some(j) = next {
            self.release_button(id, cur, false);
            self.pressed.push((id, j));
            self.buttons[j].held = true;
            self.act(j, true);
        }
    }

    fn act(&mut self, i: usize, down: bool) {
        match self.buttons[i].action {
            Special::Key(key) => self.emit(Virtual::Key { key, down }),
            Special::Mouse(button) => self.emit(Virtual::Mouse { button, down }),
            Special::Menu if !down => self.emit(Virtual::RuntimeMenu),
            Special::ToggleControls if !down => {
                self.hidden = !self.hidden;
                if self.hidden {
                    self.release_stick();
                }
            }
            Special::VirtualMouse if !down && !self.grabbing => {
                self.virtual_mouse = !self.virtual_mouse;
            }
            Special::Keyboard if !down => self.emit(Virtual::ToggleKeyboard),
            Special::Drawer if !down => self.drawer_open = !self.drawer_open,
            _ => {}
        }
    }

    fn move_stick(&mut self, x: f32, y: f32) {
        let r = self.joystick;
        let c = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let (mut dx, mut dy) = (x - c.0, y - c.1);
        let radius = dx.hypot(dy);
        let max = r.w / 2.0 - r.w / 8.0;
        if radius > max {
            dx = dx * max / radius;
            dy = dy * max / radius;
        }
        self.thumb = (dx, dy);
        if radius >= max * DEAD_ZONE {
            // Normalised like callbackMoveX: thumb position over the frame, y up.
            let xv = (dx + r.w / 2.0) / r.w * 2.0 - 1.0;
            let yv = -(dy + r.h / 2.0) / r.h * 2.0 + 1.0;
            self.stick_direction(xv, yv);
        }
    }

    fn release_stick(&mut self) {
        if self.stick_touch.take().is_some() || self.direction.is_some() {
            self.thumb = (0.0, 0.0);
            self.stick_direction(0.0, 0.0);
        }
    }

    /// Eight directions from east counter-clockwise, each pressing W/A/S/D like Pojav.
    fn stick_direction(&mut self, xv: f32, yv: f32) {
        let dir = if xv != 0.0 && yv != 0.0 {
            let deg = yv.atan2(xv).to_degrees().rem_euclid(360.0);
            Some(((deg + 22.5) / 45.0) as u8 % 8)
        } else {
            None
        };
        if dir == self.direction {
            return;
        }
        self.direction = dir;
        let d = dir.map_or(-1, |d| d as i32);
        for (key, down) in [
            (VKey::W, (1..=3).contains(&d)),
            (VKey::A, (3..=5).contains(&d)),
            (VKey::S, (5..=7).contains(&d)),
            (VKey::D, d == 7 || d == 0 || d == 1),
        ] {
            self.emit(Virtual::Key { key, down });
        }
    }
}

fn track(s: &mut Surface, x: f32, y: f32) {
    s.last = (x, y);
    let (dx, dy) = (x - s.start.0, y - s.start.1);
    // clickRange: a 5-point box starting 2 points up and left of the contact.
    if dx < -2.0 || dy < -2.0 || dx >= 3.0 || dy >= 3.0 {
        s.click = false;
    }
    if !s.long_began && dx.hypot(dy) > LONG_PRESS_SLOP {
        s.long_failed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An 11-inch iPad in landscape: 1194 x 834 points at 2x.
    fn ipad() -> PojavControls {
        let mut c = PojavControls::default();
        c.set_screen(2388.0, 1668.0, 2.0, 4.0);
        c.set_grabbing(true);
        c
    }

    fn center(r: Rect) -> (f32, f32) {
        ((r.x + r.w / 2.0) * 2.0, (r.y + r.h / 2.0) * 2.0)
    }

    fn find(c: &PojavControls, label: &str) -> usize {
        c.buttons.iter().position(|b| b.label == label).unwrap()
    }

    #[test]
    fn layout_matches_pojav_default() {
        let c = ipad();
        let jump = &c.buttons[find(&c, "Jump")];
        assert!((jump.rect.x - (0.948_784_95 * 1194.0 - 69.6)).abs() < 1e-3);
        let hide = &c.buttons[find(&c, "Hide\nGUI")];
        assert_eq!((hide.rect.x + hide.rect.w, hide.rect.y), (1194.0, 0.0));
        // Top-right row: Inventory, Pause, Runtime Menu, Hide GUI, 2 points apart.
        let inv = c.buttons[find(&c, "Inventory")].rect;
        let pause = c.buttons[find(&c, "Pause")].rect;
        let menu = c.buttons[find(&c, "Runtime\nMenu")].rect;
        assert!((inv.x + inv.w + 2.0 - pause.x).abs() < 1e-3);
        assert!((pause.x + pause.w + 2.0 - menu.x).abs() < 1e-3);
        assert!((menu.x + menu.w + 2.0 - hide.rect.x).abs() < 1e-3);
        let j = c.joystick;
        assert!((j.y + j.h - 0.975_341_8 * 834.0).abs() < 1e-3);
    }

    #[test]
    fn joystick_presses_wasd_in_eight_directions() {
        let mut c = ipad();
        let (cx, cy) = center(c.joystick);
        c.down(1, cx, cy, 0.0);
        assert!(c.take().is_empty(), "the centre is inside the dead zone");
        // Exactly vertical counts as no direction in Pojav (xValue == 0); fingers never are.
        c.moved(1, cx + 1.0, cy - 140.0, 0.1);
        let keys: Vec<_> = c.take();
        assert!(keys.contains(&Virtual::Key {
            key: VKey::W,
            down: true
        }));
        assert!(keys.contains(&Virtual::Key {
            key: VKey::D,
            down: false
        }));
        c.moved(1, cx - 100.0, cy - 100.0, 0.2);
        let keys = c.take();
        assert!(keys.contains(&Virtual::Key {
            key: VKey::W,
            down: true
        }));
        assert!(keys.contains(&Virtual::Key {
            key: VKey::A,
            down: true
        }));
        // Back inside the dead zone: the last direction stays held.
        c.moved(1, cx - 5.0, cy - 5.0, 0.3);
        assert!(c.take().is_empty());
        c.up(1, cx, cy, 0.4);
        let keys = c.take();
        assert!(keys.contains(&Virtual::Key {
            key: VKey::W,
            down: false
        }));
        assert!(keys.contains(&Virtual::Key {
            key: VKey::A,
            down: false
        }));
    }

    #[test]
    fn tap_uses_and_hold_breaks() {
        let mut c = ipad();
        c.down(5, 1200.0, 600.0, 1.0);
        c.moved(5, 1201.0, 601.0, 1.05);
        c.up(5, 1201.0, 601.0, 1.1);
        c.update(1.1);
        let v = c.take();
        assert!(v.contains(&Virtual::Mouse {
            button: MouseButton::Right,
            down: true
        }));
        c.update(1.2);
        assert!(c.take().contains(&Virtual::Mouse {
            button: MouseButton::Right,
            down: false
        }));
        c.down(6, 1200.0, 600.0, 2.0);
        c.update(2.3);
        assert!(c.take().iter().all(|v| !matches!(v, Virtual::Mouse { .. })));
        c.update(2.41);
        assert!(c.take().contains(&Virtual::Mouse {
            button: MouseButton::Left,
            down: true
        }));
        // Turning while holding keeps breaking.
        c.moved(6, 1300.0, 600.0, 2.5);
        assert!(c.take().contains(&Virtual::Look { dx: 100.0, dy: 0.0 }));
        c.up(6, 1300.0, 600.0, 3.0);
        assert!(c.take().contains(&Virtual::Mouse {
            button: MouseButton::Left,
            down: false
        }));
        // A drag is neither.
        c.down(7, 1200.0, 600.0, 4.0);
        c.moved(7, 1240.0, 600.0, 4.1);
        c.update(4.5);
        c.up(7, 1240.0, 600.0, 4.6);
        assert!(c.take().iter().all(|v| matches!(v, Virtual::Look { .. })));
    }

    #[test]
    fn hotbar_taps_select_and_double_tap_swaps() {
        let mut c = ipad();
        // GUI scale 4: the bar is 720 px wide, centred, 80 px tall.
        let y = 1668.0 - 40.0;
        let x0 = 1194.0 - 360.0;
        c.down(1, x0 + 80.0 * 2.5, y, 0.0);
        c.up(1, x0 + 80.0 * 2.5, y, 0.05);
        let v = c.take();
        assert!(v.contains(&Virtual::Key {
            key: VKey::Hotbar(2),
            down: true
        }));
        c.down(1, x0 + 80.0 * 2.5, y, 0.2);
        c.up(1, x0 + 80.0 * 2.5, y, 0.25);
        assert!(c.take().contains(&Virtual::Key {
            key: VKey::F,
            down: true
        }));
        c.down(2, x0 + 10.0, y, 1.0);
        c.update(1.5);
        assert!(c.take().contains(&Virtual::Key {
            key: VKey::Q,
            down: true
        }));
        c.up(2, x0 + 10.0, y, 1.6);
        assert!(c.take().contains(&Virtual::Key {
            key: VKey::Q,
            down: false
        }));
    }

    #[test]
    fn toggles_swipes_and_drawer() {
        let mut c = ipad();
        let sprint = find(&c, "Sprint");
        let (x, y) = center(c.buttons[sprint].rect);
        c.down(1, x, y, 0.0);
        assert!(c.take().iter().all(|v| !matches!(v, Virtual::Key { .. })));
        c.up(1, x, y, 0.1);
        assert!(c.take().contains(&Virtual::Key {
            key: VKey::LeftControl,
            down: true
        }));
        assert!(c.buttons[sprint].on);
        // Left click, slid onto right click.
        let (lx, ly) = center(c.buttons[find(&c, "Left\nClick")].rect);
        let (rx, ry) = center(c.buttons[find(&c, "Right\nClick")].rect);
        c.down(2, lx, ly, 1.0);
        c.moved(2, rx, ry, 1.1);
        let v = c.take();
        assert!(v.contains(&Virtual::Mouse {
            button: MouseButton::Left,
            down: false
        }));
        assert!(v.contains(&Virtual::Mouse {
            button: MouseButton::Right,
            down: true
        }));
        c.up(2, rx, ry, 1.2);
        assert!(c.take().contains(&Virtual::Mouse {
            button: MouseButton::Right,
            down: false
        }));
        // Drawer children appear only when opened.
        let chat = find(&c, "Chat");
        assert!(!c.visible(chat));
        let (mx, my) = center(c.buttons[find(&c, "More")].rect);
        c.down(3, mx, my, 2.0);
        c.up(3, mx, my, 2.1);
        assert!(c.visible(chat));
    }

    #[test]
    fn menus_move_the_cursor_and_tap_left_clicks() {
        let mut c = ipad();
        c.set_grabbing(false);
        c.down(1, 400.0, 300.0, 0.0);
        c.moved(1, 420.0, 300.0, 0.1);
        let v = c.take();
        assert!(v.contains(&Virtual::Cursor { x: 400.0, y: 300.0 }));
        assert!(v.contains(&Virtual::Cursor { x: 420.0, y: 300.0 }));
        c.up(1, 420.0, 300.0, 0.15);
        assert!(c.take().is_empty(), "moved out of the click box");
        c.down(1, 400.0, 300.0, 1.0);
        c.up(1, 400.0, 300.0, 1.05);
        assert!(c.take().contains(&Virtual::Mouse {
            button: MouseButton::Left,
            down: true
        }));
    }
}
