//! Game input independent of any platform: held movement keys, and PojavLauncher's on-screen
//! touch controls (`pojav`), which emulate a keyboard and mouse.

pub mod pojav;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
