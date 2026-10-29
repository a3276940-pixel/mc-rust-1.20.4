//! The default bitmap font, assembled from the jar's font providers (`font/include/*.json`):
//! glyph cells, widths measured from pixel coverage, and space advances, as vanilla does.

use crate::png::Image;
use mc_protocol::json::Json;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    /// Index into `Font::pages`.
    pub page: usize,
    /// Cell in page pixels.
    pub u: u32,
    pub v: u32,
    pub cell_w: u32,
    pub cell_h: u32,
    /// Scale from page pixels to GUI pixels (provider height / cell height).
    pub scale: f32,
    /// Vertical offset in GUI pixels from the line top (7 - ascent).
    pub y_offset: f32,
    /// Advance in GUI pixels, including the 1px gap.
    pub advance: f32,
}

pub struct Font {
    pub pages: Vec<Image>,
    glyphs: HashMap<char, Glyph>,
    spaces: HashMap<char, f32>,
}

pub const LINE_HEIGHT: f32 = 9.0;

impl Font {
    /// `read` loads a resource path such as `assets/minecraft/font/include/default.json`.
    pub fn load(read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Font, String> {
        let mut font = Font {
            pages: Vec::new(),
            glyphs: HashMap::new(),
            spaces: HashMap::new(),
        };
        font.add_file(read, "minecraft:default", 0)?;
        if font.glyphs.is_empty() {
            return Err("font has no bitmap glyphs".into());
        }
        Ok(font)
    }

    fn add_file(
        &mut self,
        read: &dyn Fn(&str) -> Option<Vec<u8>>,
        id: &str,
        depth: usize,
    ) -> Result<(), String> {
        if depth > 8 {
            return Err("font references nest too deep".into());
        }
        let path = format!("assets/{}/font/{}.json", namespace(id), path_of(id));
        let Some(bytes) = read(&path) else {
            // Optional providers (e.g. unifont, which lives outside the jar) are skipped.
            return Ok(());
        };
        let json =
            Json::parse(&String::from_utf8_lossy(&bytes)).map_err(|e| format!("{path}: {e}"))?;
        for p in json
            .get("providers")
            .and_then(Json::as_array)
            .unwrap_or_default()
        {
            match p.get("type").and_then(Json::as_str) {
                Some("reference") => {
                    if let Some(r) = p.get("id").and_then(Json::as_str) {
                        self.add_file(read, r, depth + 1)?;
                    }
                }
                Some("space") => {
                    if let Some(Json::Object(adv)) = p.get("advances") {
                        for (k, v) in adv {
                            if let (Some(c), Some(a)) = (k.chars().next(), v.as_f64()) {
                                self.spaces.entry(c).or_insert(a as f32);
                            }
                        }
                    }
                }
                Some("bitmap") => self.add_bitmap(read, p)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn add_bitmap(
        &mut self,
        read: &dyn Fn(&str) -> Option<Vec<u8>>,
        p: &Json,
    ) -> Result<(), String> {
        let file = p
            .get("file")
            .and_then(Json::as_str)
            .ok_or("bitmap provider without file")?;
        let path = format!("assets/{}/textures/{}", namespace(file), path_of(file));
        let Some(bytes) = read(&path) else {
            return Ok(());
        };
        let img = crate::png::decode(&bytes).map_err(|e| format!("{path}: {e}"))?;
        let rows: Vec<Vec<char>> = p
            .get("chars")
            .and_then(Json::as_array)
            .unwrap_or_default()
            .iter()
            .filter_map(|r| r.as_str().map(|s| s.chars().collect()))
            .collect();
        if rows.is_empty() || rows[0].is_empty() {
            return Ok(());
        }
        let height = p.get("height").and_then(Json::as_f64).unwrap_or(8.0) as f32;
        let ascent = p.get("ascent").and_then(Json::as_f64).unwrap_or(7.0) as f32;
        let cell_w = img.width / rows[0].len() as u32;
        let cell_h = img.height / rows.len() as u32;
        let scale = height / cell_h as f32;
        let page = self.pages.len();
        for (ry, row) in rows.iter().enumerate() {
            for (rx, &c) in row.iter().enumerate() {
                if c == '\0' || self.glyphs.contains_key(&c) {
                    continue;
                }
                let (u, v) = (rx as u32 * cell_w, ry as u32 * cell_h);
                // Width = rightmost column with any opaque pixel, +1.
                let mut width = 0;
                for x in (0..cell_w).rev() {
                    if (0..cell_h).any(|y| img.pixel(u + x, v + y)[3] != 0) {
                        width = x + 1;
                        break;
                    }
                }
                if width == 0 {
                    continue;
                }
                self.glyphs.insert(
                    c,
                    Glyph {
                        page,
                        u,
                        v,
                        cell_w,
                        cell_h,
                        scale,
                        y_offset: 7.0 - ascent,
                        advance: (width as f32 * scale + 0.5).floor() + 1.0,
                    },
                );
            }
        }
        self.pages.push(img);
        Ok(())
    }

    pub fn glyph(&self, c: char) -> Option<&Glyph> {
        self.glyphs.get(&c).or_else(|| self.glyphs.get(&'?'))
    }

    pub fn advance(&self, c: char) -> f32 {
        if let Some(a) = self.spaces.get(&c) {
            return *a;
        }
        if c == ' ' {
            return 4.0;
        }
        self.glyph(c).map_or(0.0, |g| g.advance)
    }

    /// Width in GUI pixels, ignoring formatting codes (§x).
    pub fn width(&self, s: &str) -> f32 {
        let mut w = 0.0;
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            if c == '§' {
                chars.next();
                continue;
            }
            w += self.advance(c);
        }
        w
    }

    /// Greedy word wrap to `max` GUI pixels.
    pub fn wrap(&self, s: &str, max: f32) -> Vec<String> {
        let mut out = Vec::new();
        for para in s.split('\n') {
            let mut line = String::new();
            for word in para.split(' ') {
                let candidate = if line.is_empty() {
                    word.to_owned()
                } else {
                    format!("{line} {word}")
                };
                if self.width(&candidate) <= max || line.is_empty() {
                    line = candidate;
                } else {
                    out.push(std::mem::take(&mut line));
                    line = word.to_owned();
                }
            }
            out.push(line);
        }
        out
    }
}

fn namespace(id: &str) -> &str {
    id.split_once(':').map_or("minecraft", |(ns, _)| ns)
}

fn path_of(id: &str) -> &str {
    id.split_once(':').map_or(id, |(_, p)| p)
}
