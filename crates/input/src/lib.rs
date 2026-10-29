//! Game input independent of any platform: held movement keys, and on-screen touch controls
//! (joystick, jump and sneak buttons, look drag, tap and long-press gestures). Front-ends feed
//! events in GUI coordinates; the game reads movement, look deltas and actions.
//!
//! Touch layout: a joystick bottom-left (pushed to its edge while pointing forward = sprint),
//! jump bottom-right with a sneak toggle above it, everything else turns the camera. A short
//! tap there attacks / breaks; holding still for 0.4 s uses / places.

/// Movement keys (WASD, space, shift, ctrl on a keyboard).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameKey {
    Forward,
    Back,
    Left,
    Right,
    Jump,
    Sneak,
    Sprint,
}

/// Movement for one tick, in vanilla's `Input` terms.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Movement {
    pub forward: f32,
    pub left: f32,
    pub jump: bool,
    pub sneak: bool,
    pub sprint: bool,
}

impl Movement {
    /// Combine two sources (keyboard and touch): impulses add and clamp, buttons OR.
    pub fn merge(self, o: Movement) -> Movement {
        Movement {
            forward: (self.forward + o.forward).clamp(-1.0, 1.0),
            left: (self.left + o.left).clamp(-1.0, 1.0),
            jump: self.jump || o.jump,
            sneak: self.sneak || o.sneak,
            sprint: self.sprint || o.sprint,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Tap: attack the entity or break the block under the crosshair.
    Attack,
    /// Long press: use the item / place a block.
    Use,
}

/// Held movement keys.
#[derive(Clone, Copy, Debug, Default)]
pub struct Keys {
    held: [bool; 7],
}

impl Keys {
    pub fn set(&mut self, key: GameKey, down: bool) {
        self.held[key as usize] = down;
    }

    pub fn is_down(&self, key: GameKey) -> bool {
        self.held[key as usize]
    }

    /// Release everything (vanilla releases all keys when a screen opens).
    pub fn clear(&mut self) {
        self.held = [false; 7];
    }

    /// `KeyboardInput.tick`: opposite keys cancel.
    pub fn movement(&self) -> Movement {
        let axis = |pos: GameKey, neg: GameKey| {
            (self.is_down(pos) as i32 - self.is_down(neg) as i32) as f32
        };
        Movement {
            forward: axis(GameKey::Forward, GameKey::Back),
            left: axis(GameKey::Left, GameKey::Right),
            jump: self.is_down(GameKey::Jump),
            sneak: self.is_down(GameKey::Sneak),
            sprint: self.is_down(GameKey::Sprint),
        }
    }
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

/// Where the touch controls sit, in GUI units.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Layout {
    pub stick_center: (f32, f32),
    pub stick_radius: f32,
    pub jump: Rect,
    pub sneak: Rect,
}

impl Layout {
    pub fn new(w: f32, h: f32) -> Layout {
        let r = 28.0;
        let m = 14.0;
        let b = 26.0;
        Layout {
            stick_center: (m + r, h - m - r),
            stick_radius: r,
            jump: Rect {
                x: w - m - b,
                y: h - m - b,
                w: b,
                h: b,
            },
            sneak: Rect {
                x: w - m - b,
                y: h - m - 2.0 * b - 6.0,
                w: b,
                h: b,
            },
        }
    }
}

/// A touch shorter than this that stays put is a tap.
pub const TAP_SECONDS: f64 = 0.25;
/// Holding still this long is a long press.
pub const LONG_PRESS_SECONDS: f64 = 0.4;
/// Movement (GUI units) beyond which a touch is a drag, not a tap or long press.
pub const SLOP: f32 = 5.0;
const DEAD_ZONE: f32 = 0.12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Stick,
    Jump,
    Sneak,
    Look,
}

#[derive(Clone, Copy, Debug)]
struct Touch {
    id: u64,
    role: Role,
    start: (f32, f32),
    last: (f32, f32),
    t0: f64,
    dragged: bool,
    long_fired: bool,
}

#[derive(Clone, Debug, Default)]
pub struct TouchControls {
    pub layout: Layout,
    touches: Vec<Touch>,
    look: (f32, f32),
    actions: Vec<Action>,
    /// Knob offset from the stick centre, in GUI units (clamped to the radius).
    knob: (f32, f32),
    pub sneak_on: bool,
}

impl TouchControls {
    pub fn set_layout(&mut self, w: f32, h: f32) {
        self.layout = Layout::new(w, h);
    }

    /// A finger went down at (x, y) at time `t` (seconds).
    pub fn down(&mut self, id: u64, x: f32, y: f32, t: f64) {
        let l = &self.layout;
        let (cx, cy) = l.stick_center;
        let near_stick = (x - cx).hypot(y - cy) <= l.stick_radius * 1.4;
        let role = if near_stick && !self.touches.iter().any(|t| t.role == Role::Stick) {
            Role::Stick
        } else if l.jump.contains(x, y) {
            Role::Jump
        } else if l.sneak.contains(x, y) {
            self.sneak_on = !self.sneak_on;
            Role::Sneak
        } else {
            Role::Look
        };
        self.touches.retain(|t| t.id != id);
        self.touches.push(Touch {
            id,
            role,
            start: (x, y),
            last: (x, y),
            t0: t,
            dragged: false,
            long_fired: false,
        });
        if role == Role::Stick {
            self.set_knob(x, y);
        }
    }

    pub fn moved(&mut self, id: u64, x: f32, y: f32) {
        let Some(i) = self.touches.iter().position(|t| t.id == id) else {
            return;
        };
        let t = &mut self.touches[i];
        let (lx, ly) = t.last;
        t.last = (x, y);
        if (x - t.start.0).hypot(y - t.start.1) > SLOP {
            t.dragged = true;
        }
        match t.role {
            Role::Stick => self.set_knob(x, y),
            Role::Look => {
                self.look.0 += x - lx;
                self.look.1 += y - ly;
            }
            Role::Jump | Role::Sneak => {}
        }
    }

    pub fn up(&mut self, id: u64, t: f64) {
        let Some(i) = self.touches.iter().position(|x| x.id == id) else {
            return;
        };
        let touch = self.touches.remove(i);
        match touch.role {
            Role::Stick => self.knob = (0.0, 0.0),
            Role::Look if !touch.dragged && !touch.long_fired && t - touch.t0 < TAP_SECONDS => {
                self.actions.push(Action::Attack)
            }
            _ => {}
        }
    }

    /// Lifted without a gesture (the system took the touch, or a screen opened).
    pub fn cancel(&mut self, id: u64) {
        if let Some(i) = self.touches.iter().position(|x| x.id == id) {
            if self.touches.remove(i).role == Role::Stick {
                self.knob = (0.0, 0.0);
            }
        }
    }

    pub fn cancel_all(&mut self) {
        self.touches.clear();
        self.knob = (0.0, 0.0);
        self.look = (0.0, 0.0);
    }

    /// Fire long presses that reached their time.
    pub fn update(&mut self, t: f64) {
        for touch in &mut self.touches {
            if touch.role == Role::Look
                && !touch.dragged
                && !touch.long_fired
                && t - touch.t0 >= LONG_PRESS_SECONDS
            {
                touch.long_fired = true;
                self.actions.push(Action::Use);
            }
        }
    }

    fn set_knob(&mut self, x: f32, y: f32) {
        let (cx, cy) = self.layout.stick_center;
        let r = self.layout.stick_radius;
        let (dx, dy) = (x - cx, y - cy);
        let d = dx.hypot(dy);
        self.knob = if d > r {
            (dx / d * r, dy / d * r)
        } else {
            (dx, dy)
        };
    }

    pub fn knob(&self) -> (f32, f32) {
        self.knob
    }

    pub fn movement(&self) -> Movement {
        let r = self.layout.stick_radius.max(1.0);
        let (mut left, mut forward) = (-self.knob.0 / r, -self.knob.1 / r);
        let mag = left.hypot(forward);
        if mag < DEAD_ZONE {
            (left, forward) = (0.0, 0.0);
        }
        Movement {
            forward,
            left,
            jump: self.touches.iter().any(|t| t.role == Role::Jump),
            sneak: self.sneak_on,
            // Pushed to the rim while pointing mostly forward.
            sprint: mag >= 0.97 && forward >= 0.8,
        }
    }

    /// Camera drag since the last call, in GUI units.
    pub fn take_look(&mut self) -> (f32, f32) {
        std::mem::take(&mut self.look)
    }

    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.actions)
    }

    pub fn jump_held(&self) -> bool {
        self.touches.iter().any(|t| t.role == Role::Jump)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn controls() -> TouchControls {
        let mut c = TouchControls::default();
        c.set_layout(400.0, 240.0);
        c
    }

    #[test]
    fn keys_cancel_and_combine() {
        let mut k = Keys::default();
        k.set(GameKey::Forward, true);
        k.set(GameKey::Left, true);
        k.set(GameKey::Right, true);
        let m = k.movement();
        assert_eq!((m.forward, m.left), (1.0, 0.0));
        let t = Movement {
            forward: 0.5,
            left: -0.5,
            ..Default::default()
        };
        assert_eq!(m.merge(t).forward, 1.0);
        assert_eq!(m.merge(t).left, -0.5);
    }

    #[test]
    fn joystick_gives_analog_movement_and_sprint_at_the_rim() {
        let mut c = controls();
        let (cx, cy) = c.layout.stick_center;
        let r = c.layout.stick_radius;
        c.down(1, cx, cy, 0.0);
        assert_eq!(c.movement().forward, 0.0);
        c.moved(1, cx, cy - r * 0.5);
        let m = c.movement();
        assert!((m.forward - 0.5).abs() < 1e-6 && m.left == 0.0 && !m.sprint);
        c.moved(1, cx - r * 3.0, cy);
        let m = c.movement();
        assert!(
            (m.left - 1.0).abs() < 1e-6,
            "clamped to the rim, pointing left"
        );
        assert!(!m.sprint, "sprint needs forward");
        c.moved(1, cx, cy - r * 2.0);
        assert!(c.movement().sprint);
        c.up(1, 0.5);
        assert_eq!(c.movement(), Movement::default());
    }

    #[test]
    fn taps_long_presses_and_drags() {
        let mut c = controls();
        // Tap.
        c.down(5, 200.0, 100.0, 1.0);
        c.up(5, 1.1);
        assert_eq!(c.take_actions(), vec![Action::Attack]);
        // Long press fires once, and lifting afterwards is not a tap.
        c.down(6, 200.0, 100.0, 2.0);
        c.update(2.3);
        assert!(c.take_actions().is_empty());
        c.update(2.45);
        c.update(2.6);
        assert_eq!(c.take_actions(), vec![Action::Use]);
        c.up(6, 2.7);
        assert!(c.take_actions().is_empty());
        // A drag turns the camera and is neither.
        c.down(7, 200.0, 100.0, 3.0);
        c.moved(7, 230.0, 90.0);
        c.update(3.5);
        c.up(7, 3.6);
        assert!(c.take_actions().is_empty());
        assert_eq!(c.take_look(), (30.0, -10.0));
        assert_eq!(c.take_look(), (0.0, 0.0));
    }

    #[test]
    fn buttons_and_multitouch() {
        let mut c = controls();
        let (cx, cy) = c.layout.stick_center;
        let j = c.layout.jump;
        let s = c.layout.sneak;
        c.down(1, cx, cy - 20.0, 0.0);
        c.moved(1, cx, cy - 40.0);
        c.down(2, j.x + 2.0, j.y + 2.0, 0.0);
        c.down(3, 200.0, 50.0, 0.0);
        c.moved(3, 210.0, 50.0);
        let m = c.movement();
        assert!(m.forward > 0.9 && m.jump);
        assert_eq!(c.take_look(), (10.0, 0.0));
        c.up(2, 0.1);
        assert!(!c.movement().jump);
        c.down(4, s.x + 1.0, s.y + 1.0, 0.2);
        c.up(4, 0.3);
        assert!(c.movement().sneak, "sneak toggles on");
        c.down(4, s.x + 1.0, s.y + 1.0, 0.4);
        c.up(4, 0.5);
        assert!(!c.movement().sneak);
    }
}
