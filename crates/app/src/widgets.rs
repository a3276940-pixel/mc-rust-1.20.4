//! Buttons and text fields drawn like 1.20.4's `Button` and `EditBox`.

use crate::gfx::Gfx;
use crate::Key;
use mc_render::DrawList;

#[derive(Clone, Debug)]
pub struct Button {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub label: String,
    pub active: bool,
}

impl Button {
    pub fn new(x: f32, y: f32, w: f32, label: impl Into<String>) -> Button {
        Button {
            x,
            y,
            w,
            h: 20.0,
            label: label.into(),
            active: true,
        }
    }

    pub fn active(mut self, a: bool) -> Button {
        self.active = a;
        self
    }

    pub fn contains(&self, mx: f32, my: f32) -> bool {
        mx >= self.x && my >= self.y && mx < self.x + self.w && my < self.y + self.h
    }

    pub fn clicked(&self, mx: f32, my: f32) -> bool {
        self.active && self.contains(mx, my)
    }

    pub fn draw(&self, g: &Gfx, d: &mut DrawList, mouse: Option<(f32, f32)>) {
        let hovered = mouse.is_some_and(|(mx, my)| self.contains(mx, my));
        let sprite = if !self.active {
            "gui/sprites/widget/button_disabled"
        } else if hovered {
            "gui/sprites/widget/button_highlighted"
        } else {
            "gui/sprites/widget/button"
        };
        g.blit(d, sprite, self.x, self.y, self.w, self.h);
        let color = if self.active { 0xFFFFFF } else { 0xA0A0A0 };
        // Clip long labels the simple way: drop characters until it fits.
        let mut label = self.label.clone();
        while g.width(&label) > self.w - 4.0 && !label.is_empty() {
            label.pop();
        }
        g.text_centered(
            d,
            &label,
            self.x + self.w / 2.0,
            self.y + (self.h - 8.0) / 2.0,
            color,
        );
    }
}

#[derive(Clone, Debug)]
pub struct TextField {
    pub value: String,
    /// Cursor position in chars.
    pub cursor: usize,
    pub focused: bool,
    pub max_len: usize,
}

impl TextField {
    pub fn new(value: &str, max_len: usize) -> TextField {
        TextField {
            value: value.to_owned(),
            cursor: value.chars().count(),
            focused: false,
            max_len,
        }
    }

    pub fn focused(mut self) -> TextField {
        self.focused = true;
        self
    }

    pub fn insert(&mut self, s: &str) {
        for c in s.chars() {
            if c.is_control() || c == '§' || self.value.chars().count() >= self.max_len {
                continue;
            }
            let at = self.byte_index(self.cursor);
            self.value.insert(at, c);
            self.cursor += 1;
        }
    }

    fn byte_index(&self, chars: usize) -> usize {
        self.value
            .char_indices()
            .nth(chars)
            .map_or(self.value.len(), |(i, _)| i)
    }

    pub fn key(&mut self, k: Key) {
        let len = self.value.chars().count();
        match k {
            Key::Backspace if self.cursor > 0 => {
                let at = self.byte_index(self.cursor - 1);
                self.value.remove(at);
                self.cursor -= 1;
            }
            Key::Delete if self.cursor < len => {
                let at = self.byte_index(self.cursor);
                self.value.remove(at);
            }
            Key::Left => self.cursor = self.cursor.saturating_sub(1),
            Key::Right => self.cursor = (self.cursor + 1).min(len),
            Key::Home => self.cursor = 0,
            Key::End => self.cursor = len,
            _ => {}
        }
    }

    /// `x, y, w, h` is the box. Vanilla draws text at x+4 in color E0E0E0.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&self, g: &Gfx, d: &mut DrawList, x: f32, y: f32, w: f32, h: f32, time_ms: u64) {
        let sprite = if self.focused {
            "gui/sprites/widget/text_field_highlighted"
        } else {
            "gui/sprites/widget/text_field"
        };
        g.blit(d, sprite, x, y, w, h);
        let tx = x + 4.0;
        let ty = y + (h - 8.0) / 2.0;
        // Scroll so the cursor stays visible.
        let chars: Vec<char> = self.value.chars().collect();
        let mut start = 0;
        let width_of = |a: usize, b: usize| g.width(&chars[a..b].iter().collect::<String>());
        while start < self.cursor && width_of(start, self.cursor) > w - 10.0 {
            start += 1;
        }
        let mut end = chars.len();
        while end > self.cursor && width_of(start, end) > w - 8.0 {
            end -= 1;
        }
        let visible: String = chars[start..end].iter().collect();
        g.text(d, &visible, tx, ty, 0xE0E0E0);
        if self.focused && (time_ms / 300) % 2 == 0 {
            let cx = tx + width_of(start, self.cursor);
            if self.cursor >= chars.len() {
                g.text(d, "_", cx, ty, 0xE0E0E0);
            } else {
                g.fill(d, cx, ty - 1.0, 1.0, 10.0, 0xFFD0D0D0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing() {
        let mut t = TextField::new("", 10);
        t.insert("helo");
        t.key(Key::Left);
        t.insert("l");
        assert_eq!(t.value, "hello");
        t.key(Key::End);
        t.key(Key::Backspace);
        assert_eq!(t.value, "hell");
        t.key(Key::Home);
        t.key(Key::Delete);
        assert_eq!(t.value, "ell");
        t.insert("Привет мир!!");
        assert_eq!(t.value.chars().count(), 10, "max length");
        t.insert("§a\n");
        assert_eq!(t.value.chars().count(), 10);
    }
}
